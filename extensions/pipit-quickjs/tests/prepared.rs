#![cfg(feature = "runtime")]
#![forbid(unsafe_code)]
use pipit_quickjs::*;

#[test]
fn snapshots_are_realm_local_and_live_calls_observe_replacement() -> Result<(), JsError> {
    let mut vm = JsRuntime::new(Default::default())?;
    vm.eval_script("global", "function read(v) { return v }; let gets=0; Object.defineProperty(globalThis,'lazy',{get(){++gets;return read}})")?;
    let call = vm.prepare_global("lazy")?;
    assert!(vm.prepare_global("missing").is_err());
    let key = vm.string_value("用户\0🎮")?;
    vm.eval_script("update", "read=()=>42")?;
    for _ in 0..3 {
        assert_eq!(vm.call_prepared(&call, std::slice::from_ref(&key))?, key);
    }
    assert_eq!(vm.eval_script("check", "gets")?, Value::Int(1));
    assert_eq!(vm.call_global("lazy", &[])?, Value::Int(42));
    let mut other = JsRuntime::new(Default::default())?;
    assert!(matches!(
        other.call_prepared(&call, &[]),
        Err(JsError::Host(_))
    ));
    vm.mount_module(
        "mod:live",
        "await 1; export let f=()=>1; export function swap(){f=()=>2}",
    )?;
    assert!(matches!(
        vm.prepare_export("mod:live", "f"),
        Err(JsError::Pending(_))
    ));
    vm.drain_jobs(10)?;
    let ns = vm.eval_module("mod:live")?;
    let bound = vm.prepare_export("mod:live", "f")?;
    vm.call_export("mod:live", "swap", &[])?;
    assert_eq!(vm.eval_module("mod:live")?, ns);
    assert_eq!(vm.call_prepared(&bound, &[])?, Value::Int(1));
    assert_eq!(vm.call_export("mod:live", "f", &[])?, Value::Int(2));
    vm.mount_module("mod:bad", "throw Error('reject')")?;
    for _ in 0..2 {
        assert!(matches!(
            vm.eval_module("mod:bad"),
            Err(JsError::Exception { .. })
        ));
    }
    vm.register_fn("crash", |_: &mut Scope<'_>| -> JsResult<Value> { panic!() })?;
    assert!(vm.call_global("crash", &[]).is_err());
    assert!(vm.eval_module("mod:live").is_err());
    assert!(vm.call_prepared(&bound, &[]).is_err());
    Ok(())
}

#[test]
fn cloned_snapshot_cannot_outlive_its_realm_identity() -> Result<(), JsError> {
    let stale = {
        let mut vm = JsRuntime::new(Default::default())?;
        vm.eval_script("first", "function f(){return 1}")?;
        let call = vm.prepare_global("f")?;
        call.clone()
    };
    let mut next = JsRuntime::new(Default::default())?;
    next.eval_script("next", "function f(){return 2}")?;
    assert!(matches!(
        next.call_prepared(&stale, &[]),
        Err(JsError::Host(_))
    ));
    assert_eq!(next.call_global("f", &[])?, Value::Int(2));
    Ok(())
}

#[cfg(feature = "serde")]
mod json {
    use super::*;
    use serde_json::{Value as Data, json};
    use std::time::Duration;

    #[test]
    fn plain_values_match_parse_even_with_hostile_prototypes() -> Result<(), JsError> {
        let mut vm = JsRuntime::new(Default::default())?;
        vm.eval_script(
            "setters",
            r#"
            Object.defineProperty(Object.prototype, 'trap', {set(){throw Error('setter')}});
            Object.defineProperty(Array.prototype, '0', {set(){throw Error('index')}});
            function inspect(x) {
                const desc = Object.getOwnPropertyDescriptor(x, '__proto__');
                return desc.writable && desc.enumerable && desc.configurable && desc.value.safe
                    && Object.getPrototypeOf(x) === Object.prototype && ({}).safe === undefined
                    && Array.isArray(x.trap) && Object.is(x.trap[0],-0);
            }
        "#,
        )?;
        let input = json!({"__proto__":{"safe":true},"trap":[-0.0,[],{},null,true,"\u{0}🔥\n"],
            "0":1,"01":2,"4294967295":3,"numbers":[i32::MIN, i32::MAX, i64::MIN,i64::MAX,u64::MAX,
            9007199254740993_u64,1.5,1e-8,f64::MAX,f64::MIN_POSITIVE,f64::from_bits(1)]});
        let text = vm.to_js(&input)?;
        let direct = vm.json_to_js(&input)?;
        assert_eq!(vm.js_to_json(&direct)?, vm.from_js::<Data>(&text)?);
        assert_eq!(vm.call_global("inspect", &[direct])?, Value::Bool(true));
        for n in input["numbers"].as_array().unwrap() {
            assert!(vm.json_to_js(n)?.same_value(&vm.to_js(n)?));
        }
        Ok(())
    }

    #[test]
    fn original_intrinsic_observes_each_trap_only_once() -> Result<(), JsError> {
        let mut vm = JsRuntime::new(Default::default())?;
        vm.eval_script(
            "hooks",
            r#"
            let hooks=0, getters=0, own=0, reads=0;
            function observe(key, e) {
                return new Proxy({key,e,missing:undefined, [Symbol()]:42,
                    get x() {getters++; return NaN},
                    y:{toJSON(k){hooks++; return k}},z:[,undefined,Symbol(),Infinity,-Infinity,-0],
                    ['__proto__']:7}, {
                    ownKeys(t){own++;return Reflect.ownKeys(t)},
                    get(t,k){if(k==='toJSON')reads++;return t[k]},
                    getPrototypeOf(){throw Error('unexpected probe')}
                });
            }
            function identity(x){return x}
            JSON = null;
        "#,
        )?;
        let call = vm.prepare_global("observe")?;
        let data = json!({"value": 42});
        let returned: Data = vm.call_prepared_with_key_json(&call, "击中", &data)?;
        assert_eq!(
            returned,
            json!({"key":"击中", "e":data,"x":null,"y":"y","z":[null,null,null,null,null,0], "__proto__":7})
        );
        assert_eq!(
            vm.eval_script("counts", "hooks===1 && getters===1 && own===1 && reads===1")?,
            Value::Bool(true)
        );
        for src in [
            "undefined",
            "Symbol()",
            "()=>0",
            "1n",
            "({get x(){throw Error('x')}})",
            "(()=>{let x={}; x.x=x; return x})()",
        ] {
            let value = vm.eval_script("invalid", src)?;
            assert!(vm.js_to_json(&value).is_err(), "{src}");
        }
        for src in [
            "null",
            "true",
            "false",
            "-0",
            "42",
            "NaN",
            "Infinity",
            "-Infinity",
            "-1.25",
            "'🔥'",
            "'\\ud800'",
        ] {
            let value = vm.eval_script("scalar", src)?;
            assert_eq!(vm.js_to_json(&value), vm.from_js::<Data>(&value), "{src}");
        }
        let id = vm.prepare_global("identity")?;
        assert_eq!(vm.call_prepared_value_json::<Data>(&id, &[&data])?, data);
        assert_eq!(vm.call_prepared_json::<_, Data>(&id, &[&data])?, data);
        let mut other = JsRuntime::new(Default::default())?;
        assert!(other.call_prepared_json::<_, Data>(&id, &[&data]).is_err());
        assert!(
            other
                .call_prepared_value_json::<Data>(&id, &[&data])
                .is_err()
        );
        assert!(
            other
                .call_prepared_with_key_json::<Data>(&call, "x", &data)
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn only_known_ordinary_event_results_can_skip_stringify() -> Result<(), JsError> {
        let mut vm = JsRuntime::new(Default::default())?;
        vm.eval_script("flat", r#"
            let hits=0;
            function event(key,e) {
                if (key === 'proxy') return new Proxy(e, {
                    getPrototypeOf(){throw Error('probe')},
                    ownKeys(t){hits++;return Reflect.ownKeys(t)}
                });
                if (key === 'getter') return Object.defineProperty(e,'x',{get(){hits++; return 2}, enumerable:true});
                if (key === 'hook') {e.toJSON=()=>{hits++; return 17}; return e}
                if (key === 'prototype') {Object.setPrototypeOf(e,new Proxy({}, {
                    has(){throw Error('probe')}, get(t,k){hits++;return k==='toJSON'?()=>18:undefined}
                })); return e}
                if (key === 'cycle') {e.x=e;return e}
                if (key === 'lone') {e['\ud800']=0;return e}
                if (key === 'nested') {e.x=[,undefined,Infinity];return e}
                if (key === 'wide') {for(let i=0;i<40;i++)e[i]=i;return e}
                if (key === 'float') {e.x=0.12345678912345678;return e}
                e.no=undefined; e.sym=Symbol(); e.z=-0; e.nan=NaN; e.inf=-Infinity;
                Object.defineProperty(e,'hidden',{value:1}); return e;
            }
        "#)?;
        let call = vm.prepare_global("event")?;
        let data = json!({"__proto__": 42,"用户":"🎮","value":7});
        for key in [
            "normal",
            "proxy",
            "getter",
            "hook",
            "prototype",
            "cycle",
            "lone",
            "nested",
            "wide",
            "float",
        ] {
            let direct = vm.call_prepared_event_json(&call, key, &data);
            let reference = vm.call_prepared_with_key_json::<Data>(&call, key, &data);
            assert_eq!(direct, reference, "{key}");
        }
        assert_eq!(vm.eval_script("counts", "hits")?, Value::Int(8));
        vm.eval_script(
            "inherit",
            "Object.prototype.toJSON=function(){hits++;return 43}",
        )?;
        assert_eq!(
            vm.call_prepared_event_json(&call, "normal", &data)?,
            json!(43)
        );
        assert_eq!(vm.eval_script("counts", "hits")?, Value::Int(9));
        assert!(
            JsRuntime::new(Default::default())?
                .call_prepared_event_json(&call, "normal", &data)
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn event_descriptors_and_admission_boundaries_match_stringify() -> Result<(), JsError> {
        let mut vm = JsRuntime::new(Default::default())?;
        vm.eval_script("edits", r#"
            let hiddenReads=0;
            function edit(key,e) {
                switch (key) {
                    case 'rebuild': delete e.id; e.id=42; break;
                    case 'hidden': Object.defineProperty(e,'x',{get(){hiddenReads++; throw Error('read')}}); break;
                    case 'symbol': e[Symbol('k')]=1n; break;
                    case 'bigint': e.n=1n; break;
                    case '32': case '33': for(let i=1;i<Number(key);i++) e[i]=i; break;
                    case '1024': case '1025': {
                        let s='🎮'.repeat(512)+(key==='1025'?'x':''); e[s]=s; break;
                    }
                }
                return e;
            }
        "#)?;
        let call = vm.prepare_global("edit")?;
        let data = json!({"id": 1});
        for key in [
            "rebuild", "hidden", "symbol", "bigint", "32", "33", "1024", "1025",
        ] {
            let direct = vm.call_prepared_event_json(&call, key, &data);
            let reference = vm.call_prepared_with_key_json::<Data>(&call, key, &data);
            assert_eq!(direct, reference, "{key}");
            assert_eq!(direct.is_err(), key == "bigint", "{key}");
        }
        assert_eq!(vm.eval_script("reads", "hiddenReads")?, Value::Int(0));
        Ok(())
    }

    #[test]
    fn private_keys_follow_downstream_serde_json_rules() -> Result<(), JsError> {
        let mut vm = JsRuntime::new(Default::default())?;
        vm.eval_script("private", "function event(key,e){return e}")?;
        let call = vm.prepare_global("event")?;
        for (key, text) in [
            ("$serde_json::private::Number", "42"),
            ("$serde_json::private::RawValue", "[true]"),
            ("$serde_json::private::Number", "invalid"),
            ("$serde_json::private::RawValue", "invalid"),
        ] {
            // Build the map explicitly, without deserializing the private key.
            let data = Data::Object([(key.to_owned(), Data::from(text))].into_iter().collect());
            assert_eq!(
                vm.call_prepared_event_json(&call, "key", &data),
                vm.call_prepared_with_key_json::<Data>(&call, "key", &data),
                "{key} {text}"
            );
        }
        Ok(())
    }

    #[test]
    fn bounded_input_and_serde_field_order() -> Result<(), JsError> {
        let mut vm = JsRuntime::new(SandboxLimits {
            native_depth: 4,
            ..Default::default()
        })?;
        vm.eval_script(
            "keys",
            "function keys(x){return [Object.keys(x).join(','),x.z,x.a]}",
        )?;
        let keys = vm.prepare_global("keys")?;
        #[derive(serde::Serialize)]
        struct Ordered {
            z: f32,
            a: u128,
        }
        let input = Ordered {
            z: 0.1,
            a: u128::MAX,
        };
        let expected = vm.call_global("keys", &[vm.to_js(&input)?])?;
        assert_eq!(
            vm.call_prepared_json::<_, Data>(&keys, &[&input])?,
            vm.js_to_json(&expected)?
        );
        let mut nested = Data::Null;
        for _ in 0..4 {
            nested = Data::Array(vec![nested]);
        }
        assert!(vm.json_to_js(&nested).is_ok());
        vm.eval_script("rename", "InternalError.prototype.name = 'Hijacked'")?;
        let too_deep = Data::Array(vec![nested]);
        assert_eq!(vm.json_to_js(&too_deep), Err(JsError::StackOverflow));
        assert_eq!(
            vm.call_prepared_json::<_, Data>(&keys, &[&too_deep]),
            Err(JsError::StackOverflow)
        );
        assert_eq!(
            vm.call_prepared_event_json(&keys, "k", &too_deep),
            Err(JsError::StackOverflow)
        );
        assert_eq!(
            vm.call_prepared_value_json::<Data>(&keys, &[&too_deep]),
            Err(JsError::StackOverflow)
        );
        let huge = Data::String("x".repeat(16 << 20));
        assert_eq!(vm.json_to_js(&huge), Err(JsError::MemoryLimit));
        assert_eq!(
            vm.call_prepared_json::<_, Data>(&keys, &[&huge]),
            Err(JsError::MemoryLimit)
        );
        let many = vec![&Data::Null; 4097];
        assert_eq!(
            vm.call_prepared_value_json::<Data>(&keys, &many),
            Err(JsError::MemoryLimit)
        );
        Ok(())
    }

    #[test]
    fn count_and_cumulative_input_limits_are_inclusive() -> Result<(), JsError> {
        const MAX: usize = 16 << 20;
        let mut vm = JsRuntime::new(SandboxLimits {
            memory_bytes: 256 << 20,
            stack_registers: 32768,
            ..Default::default()
        })?;
        vm.eval_script("count", "function count(){return arguments.length}")?;
        let call = vm.prepare_global("count")?;
        let args = vec![&Data::Null; 4097];
        assert_eq!(
            vm.call_prepared_value_json::<usize>(&call, &args[..4096])?,
            4096
        );
        assert_eq!(
            vm.call_prepared_json::<_, usize>(&call, &args[..4096])?,
            4096
        );
        assert_eq!(
            vm.call_prepared_json::<_, usize>(&call, &args),
            Err(JsError::MemoryLimit)
        );
        assert_eq!(
            vm.call_prepared_value_json::<usize>(&call, &args),
            Err(JsError::MemoryLimit)
        );

        // Direct: two node charges and one three-byte property key.
        let mut tree = json!({"水": "x".repeat(MAX - 32 - 3)});
        vm.json_to_js(&tree)?;
        tree["水"] = Data::String("x".repeat(MAX - 32 - 2));
        assert_eq!(vm.json_to_js(&tree), Err(JsError::MemoryLimit));
        let half = Data::String("x".repeat(MAX / 2 - 16));
        let larger = Data::String("x".repeat(MAX / 2 - 15));
        assert_eq!(
            vm.call_prepared_value_json::<usize>(&call, &[&half, &half])?,
            2
        );
        assert_eq!(
            vm.call_prepared_value_json::<usize>(&call, &[&half, &larger]),
            Err(JsError::MemoryLimit)
        );
        // Generic: each JSON string adds two bytes of quotes.
        let half = "x".repeat(MAX / 2 - 2);
        let larger = "x".repeat(MAX / 2 - 1);
        assert_eq!(
            vm.call_prepared_json::<_, usize>(&call, &[&half, &half])?,
            2
        );
        assert_eq!(
            vm.call_prepared_json::<_, usize>(&call, &[&half, &larger]),
            Err(JsError::MemoryLimit)
        );
        Ok(())
    }

    #[test]
    fn utf8_result_budget_counts_bytes_including_quotes() -> Result<(), JsError> {
        let mut vm = JsRuntime::new(SandboxLimits {
            memory_bytes: 256 << 20,
            ..Default::default()
        })?;
        vm.eval_script(
            "wide",
            "function wide(extra){return 'é'.repeat(8388607)+extra}",
        )?;
        let call = vm.prepare_global("wide")?;
        let text: String = vm.call_prepared_value_json(&call, &[&json!("")])?;
        assert_eq!(text.len() + 2, 16 << 20);
        assert_eq!(
            vm.call_prepared_value_json::<String>(&call, &[&json!("x")]),
            Err(JsError::MemoryLimit)
        );
        Ok(())
    }

    #[test]
    fn combined_call_does_not_refresh_the_budget_before_stringify() -> Result<(), JsError> {
        // Oxide 0.6 polls every 1,000 taken back edges. Each half fits
        // independently, but four polls in a single turn must interrupt.
        let make = || -> Result<JsRuntime, JsError> {
            let mut vm = JsRuntime::new(SandboxLimits {
                interrupt_polls: 4,
                ..Default::default()
            })?;
            vm.eval_script(
                "shared",
                r#"
                function work(){ let i=0; while(i<2100) i++; return i }
                function both(k,e){ work(); e.toJSON=work; return e }
            "#,
            )?;
            Ok(vm)
        };
        let mut split = make()?;
        let obj = split.json_to_js(&json!({}))?;
        let returned = split.call_global("both", &[Value::Null, obj])?;
        assert_eq!(split.from_js::<i32>(&returned)?, 2100);
        let mut combined = make()?;
        let call = combined.prepare_global("both")?;
        assert_eq!(
            combined.call_prepared_event_json(&call, "key", &json!({})),
            Err(JsError::BudgetExceeded)
        );
        Ok(())
    }

    #[test]
    fn interruption_covers_callback_and_result_hooks() -> Result<(), JsError> {
        let mut vm = JsRuntime::new(SandboxLimits {
            interrupt_polls: 8,
            ..Default::default()
        })?;
        vm.eval_script(
            "budget",
            "function spin(){while(true){}} function late(){return {toJSON:spin}}",
        )?;
        let spin = vm.prepare_global("spin")?;
        let late = vm.prepare_global("late")?;
        assert_eq!(vm.call_prepared(&spin, &[]), Err(JsError::BudgetExceeded));
        assert_eq!(
            vm.call_prepared_value_json::<Data>(&late, &[]),
            Err(JsError::BudgetExceeded)
        );
        assert_eq!(vm.eval_script("next", "42")?, Value::Int(42));
        let mut timed = JsRuntime::new(SandboxLimits {
            timeout: Some(Duration::from_millis(20)),
            interrupt_polls: u32::MAX,
            ..Default::default()
        })?;
        timed.eval_script("timer", "function late(){return {get x(){while(true){}}}}")?;
        let late = timed.prepare_global("late")?;
        assert_eq!(
            timed.call_prepared_with_key_json::<Data>(&late, "k", &Data::Null),
            Err(JsError::Timeout)
        );
        Ok(())
    }
}
