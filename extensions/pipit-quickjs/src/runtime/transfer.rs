use super::{JsError, JsRuntime, TypedArrayKind, Value};

fn invalid() -> JsError {
    JsError::Host("expected a live buffer of the requested type".into())
}

impl JsRuntime {
    pub fn array_buffer(&mut self, bytes: &[u8]) -> Result<Value, JsError> {
        self.turn("buffer", |cx| cx.new_array_buffer(bytes).map(Value::Object))
    }
    /// A static backing store is borrowed until the first write (copy on write).
    pub fn static_buffer(&mut self, bytes: &'static [u8]) -> Result<Value, JsError> {
        self.turn("buffer", |cx| {
            cx.new_static_array_buffer(bytes).map(Value::Object)
        })
    }
    pub fn with_bytes<T>(
        &self,
        value: &Value,
        read: impl FnOnce(&[u8]) -> T,
    ) -> Result<T, JsError> {
        let buffer = value.as_object().ok_or_else(invalid)?;
        self.turn("buffer", |cx| cx.with_array_buffer_bytes(buffer, read))
    }
    /// Copy a little-endian Float32, Uint32, Uint16 or Uint8 view into this realm.
    pub fn typed_array_from_bytes(
        &mut self,
        kind: TypedArrayKind,
        bytes: &[u8],
    ) -> Result<Value, JsError> {
        let width = match kind {
            TypedArrayKind::Float32 | TypedArrayKind::Uint32 => 4,
            TypedArrayKind::Uint16 => 2,
            TypedArrayKind::Uint8 => 1,
            _ => return Err(invalid()),
        };
        if !bytes.len().is_multiple_of(width) {
            return Err(invalid());
        }
        self.turn("typed-buffer", |cx| {
            let buffer = cx.new_array_buffer(bytes)?;
            cx.new_typed_array(kind, &buffer, 0, Some(bytes.len() / width))
                .map(Value::Object)
        })
    }
    pub fn float32_array(&mut self, data: &[f32]) -> Result<Value, JsError> {
        // Oxide typed views are little endian, even on big endian hosts.
        let bytes: Vec<_> = data.iter().flat_map(|n| n.to_le_bytes()).collect();
        self.typed_array_from_bytes(TypedArrayKind::Float32, &bytes)
    }
    pub fn read_f32(&self, value: &Value) -> Result<Vec<f32>, JsError> {
        let object = value.as_object().ok_or_else(invalid)?;
        let view = self
            .turn("float32", |cx| cx.typed_array_view(object))?
            .filter(|v| v.kind == TypedArrayKind::Float32)
            .ok_or_else(invalid)?;
        let size = view
            .length
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(invalid)?;
        let end = view.byte_offset.checked_add(size).ok_or_else(invalid)?;
        self.with_bytes(&Value::Object(view.buffer), |bytes| {
            let slice = bytes.get(view.byte_offset..end).ok_or_else(invalid)?;
            Ok(slice
                .as_chunks::<4>()
                .0
                .iter()
                .copied()
                .map(f32::from_le_bytes)
                .collect())
        })?
    }
}

#[cfg(feature = "serde")]
use super::vm::{CallableRef, Context, JsResult, JsString};

#[cfg(feature = "serde")]
pub(super) struct Json {
    parse: CallableRef,
    stringify: CallableRef,
}
#[cfg(feature = "serde")]
impl Json {
    pub fn new(cx: &Context) -> JsResult<Self> {
        let key = cx.runtime().intern_property_key("JSON")?;
        let Value::Object(json) = cx.get_property(&cx.global_object()?, &key)? else {
            return Err(super::vm::RuntimeError::Invariant("JSON"));
        };
        Ok(Self {
            parse: super::callable(cx, &json, "parse")?,
            stringify: super::callable(cx, &json, "stringify")?,
        })
    }
}

#[cfg(feature = "serde")]
impl JsRuntime {
    /// Use the original JSON intrinsics, never evaluate serialized text as code.
    pub fn to_js<T: serde::Serialize>(&self, value: &T) -> Result<Value, JsError> {
        let text = serde_json::to_string(value).map_err(|e| JsError::Host(e.to_string()))?;
        self.turn("JSON.parse", |cx| {
            let arg = Value::String(JsString::try_from_utf8(&text)?);
            cx.call(&self.json.parse, Value::Undefined, &[arg])
        })
    }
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
}
