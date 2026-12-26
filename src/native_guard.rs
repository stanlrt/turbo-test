//! A panic in a native function of the runtime ends the call with a JavaScript error, and so at most
//! its test file. It cannot unwind through the frames of V8: the process aborted, and the results of
//! all files were lost.

use std::panic::{catch_unwind, AssertUnwindSafe};

/// The signature of a native function.
pub(crate) trait Native:
    Copy
    + for<'s, 'i> Fn(
        &mut v8::PinScope<'s, 'i>,
        v8::FunctionCallbackArguments<'s>,
        v8::ReturnValue<'s, v8::Value>,
    )
{
}

impl<F> Native for F where
    F: Copy
        + for<'s, 'i> Fn(
            &mut v8::PinScope<'s, 'i>,
            v8::FunctionCallbackArguments<'s>,
            v8::ReturnValue<'s, v8::Value>,
        )
{
}

/// Gives a closure the signature.
fn native<F: Native>(function: F) -> F {
    function
}

pub(crate) fn guarded(function: impl Native) -> impl v8::MapFnTo<v8::FunctionCallback> {
    native(move |scope, arguments, result| {
        let call = AssertUnwindSafe(|| function(&mut *scope, arguments, result));
        if let Err(panic) = catch_unwind(call) {
            throw(scope, &crate::cli::panic_message(&*panic));
        }
    })
}

fn throw(scope: &mut v8::PinScope, reason: &str) {
    let message = format!("turbo-test: a native function failed: {reason}");
    if let Some(message) = v8::String::new(scope, &message) {
        let error = v8::Exception::error(scope, message);
        scope.throw_exception(error);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_panic_is_an_error_of_the_call() {
        crate::runner::init_v8();
        let isolate = &mut v8::Isolate::new(Default::default());
        v8::scope!(let scope, isolate);
        let context = v8::Context::new(scope, Default::default());
        let scope = &mut v8::ContextScope::new(scope, context);
        let global = context.global(scope);
        crate::runner::bind_fn(scope, global, "text", |_, arguments, _| {
            panic!("{} arguments", arguments.length())
        });
        crate::runner::bind_fn(scope, global, "plain", |_, _, _| panic!("plain"));
        crate::runner::bind_fn(scope, global, "other", |_, _, _| {
            std::panic::panic_any(1);
        });
        let source = "[text, plain, other].map((f) => { try { f(1, 2) } catch (e) { return String(e) } }).join()";
        let source = v8::String::new(scope, source).unwrap();
        let script = v8::Script::compile(scope, source, None).unwrap();
        let seen = script.run(scope).unwrap().to_rust_string_lossy(scope);
        let errors = ["2 arguments", "plain", "panic"]
            .map(|reason| format!("Error: turbo-test: a native function failed: {reason}"));
        assert_eq!(seen, errors.join(","));
    }
}
