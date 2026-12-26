//! Synchronous V8 host bindings for the Rust `convex-test-core` mock backend engine.
//!
//! Exposes `globalThis.__ttConvexCall(op, payloadJson)` and
//! `globalThis.__ttConvexDestroy(handleId)` backed by a thread-local
//! `convex_test_core::ConvexRegistry` that is cleared on isolate teardown.
use std::cell::RefCell;

use convex_test_core::ConvexRegistry;

thread_local! {
    static REGISTRY: RefCell<ConvexRegistry> = RefCell::new(ConvexRegistry::new());
}

/// Clear all `convex-test` handles owned by the current worker thread.
pub fn reset() {
    REGISTRY.with(|reg| {
        *reg.borrow_mut() = ConvexRegistry::new();
    });
}

fn native_convex_call(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let t = crate::perf_profile::start();
    let op = args.get(0).to_rust_string_lossy(scope);
    let payload = args.get(1).to_rust_string_lossy(scope);
    let response = REGISTRY.with(|reg| reg.borrow_mut().dispatch(&op, &payload));
    crate::perf_profile::stop(
        t,
        &crate::perf_profile::CONVEX_CALL,
        (payload.len() + response.len()) as u64,
    );
    if let Some(v8_str) = v8::String::new(scope, &response) {
        rv.set(v8_str.into());
    }
}

fn native_convex_destroy(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    if let Some(id) = args.get(0).number_value(scope) {
        if id.is_finite() && id >= 0.0 {
            REGISTRY.with(|reg| reg.borrow_mut().destroy(id as u64));
        }
    }
}

/// Bind `globalThis.__ttConvexCall` and `globalThis.__ttConvexDestroy`.
pub fn install(scope: &mut v8::PinScope, global: v8::Local<v8::Object>) {
    crate::runner::bind_fn(scope, global, "__ttConvexCall", native_convex_call);
    crate::runner::bind_fn(scope, global, "__ttConvexDestroy", native_convex_destroy);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v8_convex_bridge_roundtrip_and_reset() {
        crate::runner::init_v8();
        let isolate = &mut v8::Isolate::new(crate::runner::framework_snapshot().create_params());
        v8::scope!(let scope, isolate);
        let context = v8::Context::new(scope, Default::default());
        let scope = &mut v8::ContextScope::new(scope, context);
        let global = context.global(scope);
        install(scope, global);

        let script = v8::String::new(
            scope,
            r#"(() => {
                const created = JSON.parse(globalThis.__ttConvexCall("createInstance", JSON.stringify({ schema: null })));
                if (!created.ok) throw new Error("create failed");
                const handleId = created.value.handleId;
                const tx = JSON.parse(globalThis.__ttConvexCall("beginTransaction", JSON.stringify({ handleId, isNested: false, nowMs: 1000 })));
                if (!tx.ok) throw new Error("begin failed");
                const ins = JSON.parse(globalThis.__ttConvexCall("dbInsert", JSON.stringify({ handleId, componentPath: "", table: "items", value: { name: "a" }, nowMs: 1000 })));
                if (!ins.ok) throw new Error("insert failed");
                const got = JSON.parse(globalThis.__ttConvexCall("dbGet", JSON.stringify({ handleId, componentPath: "", table: "items", id: ins.value._id })));
                if (!got.ok || got.value.name !== "a") throw new Error("get failed");
                globalThis.__ttConvexDestroy(handleId);
                const after = JSON.parse(globalThis.__ttConvexCall("dbGet", JSON.stringify({ handleId, componentPath: "", table: "items", id: ins.value._id })));
                return { ok: created.ok && got.ok && !after.ok, name: got.value.name };
            })()"#,
        )
        .unwrap();
        let compiled = v8::Script::compile(scope, script, None).unwrap();
        let res = compiled.run(scope).unwrap();
        let json = v8::json::stringify(scope, res)
            .unwrap()
            .to_rust_string_lossy(scope);
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed["ok"], true);
        assert_eq!(parsed["name"], "a");
        reset();
        REGISTRY.with(|reg| assert_eq!(reg.borrow().instance_count(), 0));
    }
}
