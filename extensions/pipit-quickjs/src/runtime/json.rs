//! One host turn shares interrupt_polls and timeout across multiple Oxide API
//! entries. Host-side Value trees have known descriptors; script objects do not.
use super::{JsError, JsRuntime, PreparedCall, Value, vm};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value as Data;
use std::io::{self, Write};
use vm::{CallableRef, Context, JsResult, JsString, OrdinaryPropertyDescriptor, RuntimeError};

const MAX_BYTES: usize = 16 << 20;
const MAX_ARGS: usize = 4096;

pub(super) struct Json {
    parse: CallableRef,
    stringify: CallableRef,
    prototype: vm::ObjectRef,
    hook: vm::PropertyKey,
}
impl Json {
    pub fn new(cx: &Context) -> JsResult<Self> {
        let key = cx.runtime().intern_property_key("JSON")?;
        let Value::Object(json) = cx.get_property(&cx.global_object()?, &key)? else {
            return Err(super::vm::RuntimeError::Invariant("JSON"));
        };
        Ok(Self {
            parse: super::callable(cx, &json, "parse")?,
            stringify: super::callable(cx, &json, "stringify")?,
            prototype: cx.object_prototype()?,
            hook: cx.runtime().intern_property_key("toJSON")?,
        })
    }
}

impl Json {
    // Precondition: object is the very ordinary object allocated by Input,
    // not an arbitrary JS result. Reject a replaced prototype BEFORE asking
    // about inherited properties: the replacement itself could be a Proxy.
    fn flat_event(&self, cx: &Context, object: &vm::ObjectRef) -> JsResult<Option<Data>> {
        use vm::CompleteOrdinaryPropertyDescriptor::Data as Field;
        if cx.get_prototype_of(object)?.as_ref() != Some(&self.prototype)
            || cx.get_prototype_of(&self.prototype)?.is_some()
            || cx.has_property(object, &self.hook)?
        {
            return Ok(None);
        }
        let keys = cx.own_property_keys(object)?;
        // Even fully escaped, 32 pairs of <=1024 code units fit well within
        // the output cap. Skip exotic and recursive results without observing them.
        if keys.len() > 32 {
            return Ok(None);
        }
        let mut data = serde_json::Map::new();
        for key in keys {
            let Some(name) = key.to_js_string() else {
                continue;
            };
            if name.len() > 1024 || !name.is_well_formed() {
                return Ok(None);
            }
            // Downstream serde_json features can reinterpret private map keys.
            let name = name.to_utf8_lossy();
            if name.starts_with("$serde_json::private::") {
                return Ok(None);
            }
            let Some(Field {
                value, enumerable, ..
            }) = cx.get_own_property(object, &key)?
            else {
                return Ok(None);
            };
            if !enumerable {
                continue;
            }
            let field = match value {
                Value::Null => Data::Null,
                Value::Bool(v) => Data::Bool(v),
                Value::Int(n) => Data::from(n),
                Value::Float(n) if !n.is_finite() => Data::Null,
                Value::Float(0.0) => Data::from(0),
                Value::String(s) if s.len() <= 1024 && s.is_well_formed() => {
                    Data::String(s.to_utf8_lossy())
                }
                Value::Undefined | Value::Symbol(_) => continue,
                _ => return Ok(None),
            };
            data.insert(name, field);
        }
        Ok(Some(Data::Object(data)))
    }
}

enum JsonError {
    Depth,
    Memory,
    Host(String),
    Vm(RuntimeError),
}

type JsonResult<T> = Result<T, JsonError>;

impl From<RuntimeError> for JsonError {
    fn from(error: RuntimeError) -> Self {
        Self::Vm(error)
    }
}

impl From<serde_json::Error> for JsonError {
    fn from(error: serde_json::Error) -> Self {
        match error.io_error_kind() {
            Some(io::ErrorKind::FileTooLarge) => Self::Memory,
            Some(io::ErrorKind::InvalidData) => Self::Depth,
            _ => Self::Host(error.to_string()),
        }
    }
}

fn string(text: &str) -> JsResult<Value> {
    Ok(Value::String(JsString::try_from_utf8(text)?))
}

// Bound host scratch even for wide trees of empty containers. This is a
// structural budget, not the compact JSON wire quota imposed by pipit-mod.
struct Input<'a> {
    remaining: usize,
    parse: &'a CallableRef,
}
impl<'a> Input<'a> {
    fn new(json: &'a Json) -> Self {
        Self {
            remaining: MAX_BYTES,
            parse: &json.parse,
        }
    }
    fn charge(&mut self, bytes: usize) -> JsonResult<()> {
        self.remaining = self.remaining.checked_sub(bytes).ok_or(JsonError::Memory)?;
        Ok(())
    }
    fn encode(&mut self, cx: &Context, data: &Data, depth: u32) -> JsonResult<Value> {
        self.charge(16)?;
        match data {
            Data::Null => Ok(Value::Null),
            Data::Bool(v) => Ok(Value::Bool(*v)),
            Data::Number(n) => {
                if let Some(value) = n.as_f64().filter(|v| v.is_finite()) {
                    return Ok(Value::number(value));
                }
                // arbitrary_precision can preserve a valid number outside f64.
                // Let the captured parser decide its JS value, even in a subtree.
                let mut text = Text {
                    remaining: &mut self.remaining,
                    bytes: Vec::new(),
                };
                serde_json::to_writer(&mut text, n)?;
                text.parse(cx, self.parse)
            }
            Data::String(s) => {
                self.charge(s.len())?;
                Ok(string(s)?)
            }
            Data::Array(_) | Data::Object(_) if depth == 0 => Err(JsonError::Depth),
            Data::Array(values) => {
                if values.len() > self.remaining / 16 {
                    return Err(JsonError::Memory);
                }
                let mut args = Vec::with_capacity(values.len().min(1024));
                for value in values {
                    args.push(self.encode(cx, value, depth - 1)?);
                }
                Ok(Value::Object(cx.new_array_from_values(args)?))
            }
            Data::Object(values) => {
                let object = cx.new_object()?;
                for (k, v) in values {
                    self.charge(k.len())?;
                    let key = cx.runtime().intern_property_key(k)?;
                    let value = self.encode(cx, v, depth - 1)?;
                    // CreateDataProperty, NOT [[Set]]: no inherited setter (including __proto__).
                    let desc = OrdinaryPropertyDescriptor::data(value, true, true, true);
                    if !cx.define_own_property(&object, &key, &desc)? {
                        return Err(RuntimeError::Invariant("cannot define JSON field").into());
                    }
                }
                Ok(Value::Object(object))
            }
        }
    }
}

// For arbitrary Serialize, preserve field emission order, f32 spelling,
// integer map keys and 128-bit numbers. Converting through to_value loses these.
struct Text<'a> {
    remaining: &'a mut usize,
    bytes: Vec<u8>,
}
impl Text<'_> {
    fn parse(&self, cx: &Context, parse: &CallableRef) -> JsonResult<Value> {
        let text =
            std::str::from_utf8(&self.bytes).map_err(|_| RuntimeError::Invariant("JSON UTF-8"))?;
        Ok(cx.call(parse, Value::Undefined, &[string(text)?])?)
    }
}
impl Write for Text<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > *self.remaining {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        *self.remaining -= bytes.len();
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
struct Depth(u32);
impl Depth {
    fn enter(&mut self) -> io::Result<()> {
        self.0 = self.0.checked_sub(1).ok_or(io::ErrorKind::InvalidData)?;
        Ok(())
    }
}
impl serde_json::ser::Formatter for Depth {
    // RawValue bypasses begin_array/begin_object. Scan only structural bytes,
    // relative to the remaining depth of the enclosing serializer.
    fn write_raw_fragment<W: ?Sized + Write>(
        &mut self,
        writer: &mut W,
        fragment: &str,
    ) -> io::Result<()> {
        let mut nested = Depth(self.0);
        let mut quoted = false;
        let mut bytes = fragment.bytes();
        while let Some(byte) = bytes.next() {
            match byte {
                b'\\' if quoted => {
                    bytes.next();
                }
                b'"' => quoted = !quoted,
                b'[' | b'{' if !quoted => nested.enter()?,
                b']' | b'}' if !quoted => {
                    if nested.0 == self.0 {
                        return Err(io::ErrorKind::InvalidData.into());
                    }
                    nested.0 += 1;
                }
                _ => {}
            }
        }
        if quoted || nested.0 != self.0 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        writer.write_all(fragment.as_bytes())
    }
    fn begin_array<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.enter()?;
        writer.write_all(b"[")
    }
    fn begin_object<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.enter()?;
        writer.write_all(b"{")
    }
    fn end_array<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.0 += 1;
        writer.write_all(b"]")
    }
    fn end_object<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.0 += 1;
        writer.write_all(b"}")
    }
}

impl JsRuntime {
    // Only VM errors enter the engine error boundary (including poisoning).
    // Known host quotas never require constructing or printing a JS exception.
    fn json_turn<T>(
        &self,
        name: &str,
        body: impl FnOnce(&Context) -> JsonResult<T>,
    ) -> Result<T, JsError> {
        let result = self.turn(name, |cx| match body(cx) {
            Err(JsonError::Vm(error)) => Err(error),
            Err(error) => Ok(Err(error)),
            Ok(value) => Ok(Ok(value)),
        })?;
        result.map_err(|error| match error {
            JsonError::Depth => JsError::StackOverflow,
            JsonError::Memory => JsError::MemoryLimit,
            JsonError::Host(message) => JsError::Host(message),
            JsonError::Vm(error) => crate::engine::error(self.context.runtime(), name, error),
        })
    }

    /// Original generic serde wire format; use json_to_js for existing JSON trees.
    pub fn to_js<T: Serialize>(&self, value: &T) -> Result<Value, JsError> {
        let text = serde_json::to_string(value).map_err(|e| JsError::Host(e.to_string()))?;
        self.turn("JSON.parse", |cx| {
            cx.call(&self.json.parse, Value::Undefined, &[string(&text)?])
        })
    }

    /// Build plain JS data directly. Numbers outside finite f64 use the
    /// original JSON.parse and charge their wire bytes to the input budget.
    pub fn json_to_js(&self, value: &Data) -> Result<Value, JsError> {
        self.json_turn("JSON input", |cx| {
            Input::new(&self.json).encode(cx, value, self.transfer_depth)
        })
    }

    fn decode<R: DeserializeOwned>(
        &self,
        cx: &Context,
        value: &Value,
        limit: usize,
    ) -> JsonResult<R> {
        // Never probe a script object: even ownKeys or getPrototypeOf can run
        // arbitrary proxy traps. Only the captured intrinsic observes objects.
        let owned;
        let text = match value {
            Value::Null => "null",
            Value::Bool(true) => "true",
            Value::Bool(false) => "false",
            Value::Int(n) => {
                owned = n.to_string();
                &owned
            }
            Value::Float(n) if !n.is_finite() => "null",
            Value::Float(n) if *n == 0.0 => "0",
            _ => {
                let result = cx.call(
                    &self.json.stringify,
                    Value::Undefined,
                    std::slice::from_ref(value),
                )?;
                let Value::String(text) = result else {
                    return Err(JsonError::Host("not JSON".into()));
                };
                if text.len() > limit {
                    return Err(JsonError::Memory);
                }
                owned = text.to_utf8_lossy();
                &owned
            }
        };
        if text.len() > limit {
            return Err(JsonError::Memory);
        }
        Ok(serde_json::from_str(text)?)
    }

    // Keep legacy host Deserialize outside the VM panic and timeout boundary.
    pub fn from_js<T: serde::de::DeserializeOwned>(&self, value: &Value) -> Result<T, JsError> {
        let result = self.turn("JSON.stringify", |cx| {
            cx.call(
                &self.json.stringify,
                Value::Undefined,
                std::slice::from_ref(value),
            )
        })?;
        let Value::String(text) = result else {
            return Err(JsError::Host("not JSON".into()));
        };
        serde_json::from_str(&text.to_utf8_lossy()).map_err(|e| JsError::Host(e.to_string()))
    }

    /// JSON.stringify semantics with a 16 MiB UTF-8 result limit.
    pub fn js_to_json(&self, value: &Value) -> Result<Data, JsError> {
        self.json_turn("JSON output", |cx| {
            let data = match value {
                Value::Null => Data::Null,
                Value::Bool(v) => Data::Bool(*v),
                Value::Int(n) => Data::from(*n),
                Value::Float(n) if !n.is_finite() => Data::Null,
                Value::Float(n) if *n == 0.0 => Data::from(0),
                // Other float spellings affect serde number kind and rounding.
                // Lone surrogates must not be decoded lossily.
                _ => return self.decode(cx, value, MAX_BYTES),
            };
            Ok(data)
        })
    }

    fn execute(&self, cx: &Context, call: &PreparedCall, args: &[Value]) -> JsResult<Value> {
        // Host serialization is charged to this turn too. Don't start script
        // side effects after a deadline already expired during conversion.
        if self.services.expired() {
            return Err(RuntimeError::Interrupted);
        }
        let result = cx.call(&call.function, Value::Undefined, args)?;
        if self.services.expired() {
            return Err(RuntimeError::Interrupted);
        }
        Ok(result)
    }

    fn invoke<R: DeserializeOwned>(
        &self,
        cx: &Context,
        call: &PreparedCall,
        args: &[Value],
    ) -> JsonResult<R> {
        let result = self.execute(cx, call, args)?;
        self.decode(cx, &result, MAX_BYTES)
    }

    /// Generic serde arguments, callback and result share one host turn's
    /// interrupt_polls and timeout, not one underlying Oxide API entry.
    pub fn call_prepared_json<A: Serialize, R: DeserializeOwned>(
        &mut self,
        call: &PreparedCall,
        args: &[&A],
    ) -> Result<R, JsError> {
        self.check_call(call)?;
        self.json_turn("prepared JSON", |cx| {
            if args.len() > MAX_ARGS {
                return Err(JsonError::Memory);
            }
            let mut values = Vec::with_capacity(args.len());
            let mut remaining = MAX_BYTES;
            for arg in args {
                let mut text = Text {
                    remaining: &mut remaining,
                    bytes: Vec::new(),
                };
                let mut serializer =
                    serde_json::Serializer::with_formatter(&mut text, Depth(self.transfer_depth));
                arg.serialize(&mut serializer)?;
                values.push(text.parse(cx, &self.json.parse)?);
            }
            self.invoke(cx, call, &values)
        })
    }

    /// Single-turn direct conversion for already structured arguments.
    pub fn call_prepared_value_json<R: DeserializeOwned>(
        &mut self,
        call: &PreparedCall,
        args: &[&Data],
    ) -> Result<R, JsError> {
        self.check_call(call)?;
        self.json_turn("prepared values", |cx| {
            if args.len() > MAX_ARGS {
                return Err(JsonError::Memory);
            }
            let mut budget = Input::new(&self.json);
            let values = args
                .iter()
                .map(|v| budget.encode(cx, v, self.transfer_depth))
                .collect::<JsonResult<Vec<_>>>()?;
            self.invoke(cx, call, &values)
        })
    }

    fn keyed(&self, cx: &Context, key: &str, payload: &Data) -> JsonResult<[Value; 2]> {
        let mut budget = Input::new(&self.json);
        budget.charge(key.len())?;
        Ok([
            string(key)?,
            budget.encode(cx, payload, self.transfer_depth)?,
        ])
    }

    /// Specialized handler(key, payload) returning JSON data. Only a returned
    /// input object created here can qualify for direct descriptor reads.
    /// At most 32 own keys and 1024 UTF-16 units per key/string are admission
    /// checks *after* key enumeration, not bounds on Oxide scratch allocation.
    pub fn call_prepared_event_json(
        &mut self,
        call: &PreparedCall,
        key: &str,
        payload: &Data,
    ) -> Result<Data, JsError> {
        self.check_call(call)?;
        self.json_turn("prepared event", |cx| {
            let args = self.keyed(cx, key, payload)?;
            let result = self.execute(cx, call, &args)?;
            if matches!(payload, Data::Object(_))
                && result.same_value(&args[1])
                && let Value::Object(obj) = &result
                && let Some(data) = self.json.flat_event(cx, obj)?
            {
                return Ok(data);
            }
            self.decode(cx, &result, MAX_BYTES)
        })
    }

    /// Fast path for handler(key, payload) without an argument Vec.
    pub fn call_prepared_with_key_json<R: DeserializeOwned>(
        &mut self,
        call: &PreparedCall,
        key: &str,
        payload: &Data,
    ) -> Result<R, JsError> {
        self.check_call(call)?;
        self.json_turn("prepared handler", |cx| {
            self.invoke(cx, call, &self.keyed(cx, key, payload)?)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_fragments_count_containers_not_escaped_string_contents() {
        use serde_json::ser::Formatter;
        let mut depth = Depth(2);
        let mut out = Vec::new();
        let raw = r#"[{"x":"\"[[[{\\"}]"#;
        depth.write_raw_fragment(&mut out, raw).unwrap();
        assert_eq!(out, raw.as_bytes());
        depth.begin_object(&mut out).unwrap();
        assert_eq!(
            depth.write_raw_fragment(&mut out, raw).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn flat_read_admission_counts_own_keys_and_utf16_units() -> Result<(), JsError> {
        let vm = JsRuntime::new(Default::default())?;
        let admitted = |data: Data| -> Result<bool, JsError> {
            let Value::Object(obj) = vm.json_to_js(&data)? else {
                panic!()
            };
            vm.turn("flat", |cx| Ok(vm.json.flat_event(cx, &obj)?.is_some()))
        };
        for n in [32, 33] {
            let fields = (0..n).map(|i| (i.to_string(), Data::Null)).collect();
            assert_eq!(admitted(Data::Object(fields))?, n == 32);
        }
        for extra in ["", "x"] {
            let text = "🎮".repeat(512) + extra;
            assert_eq!(admitted(serde_json::json!({"x": text}))?, extra.is_empty());
            assert_eq!(admitted(serde_json::json!({(text): 1}))?, extra.is_empty());
        }
        assert!(!admitted(
            serde_json::json!({"$serde_json::private::Future": true})
        )?);
        Ok(())
    }

    #[test]
    fn output_limits_measure_utf8_not_just_code_units() -> Result<(), JsError> {
        let mut vm = JsRuntime::new(Default::default())?;
        let value = vm.eval_script("result", "({x:'水'})")?;
        let decode = |limit| vm.json_turn("limit", |cx| vm.decode::<Data>(cx, &value, limit));
        let expected = serde_json::json!({"x":"水"});
        let bytes = serde_json::to_vec(&expected).unwrap().len();
        assert_eq!(decode(bytes)?, expected);
        assert_eq!(decode(bytes - 1), Err(JsError::MemoryLimit));
        Ok(())
    }
}
