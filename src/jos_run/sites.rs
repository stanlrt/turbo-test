//! V8 exposes a second path to positions besides StackTrace::current_stack_trace.
//! Restore its CallSites before either Error.prepareStackTrace or the default formatter
//! sees them. The existing source-map lookup then receives ordinary Vite coordinates.
use super::counters;
use super::plan::Plan;
use std::sync::Arc;
use v8::{Local, Object, PinScope, Value};

pub(crate) fn restore(scope: &mut PinScope, sites: Local<v8::Array>) {
    if !counters::has_scripts(scope) {
        return;
    }
    for index in 0..sites.length() {
        let Some(site) = sites
            .get_index(scope, index)
            .and_then(|v| v.to_object(scope))
        else {
            continue;
        };
        if let Some(plan) = plan_for(scope, site) {
            restore_site(scope, site, &plan);
        }
    }
}

fn plan_for(scope: &mut PinScope, site: Local<Object>) -> Option<Arc<Plan>> {
    let id = number(scope, site, "getScriptId");
    if let Some(id) = id.filter(|&id| id > 0) {
        return counters::plan_for_id(scope, id as i32);
    }
    let file = call(scope, site, "getFileName")?;
    if !file.is_string() {
        return None;
    }
    let file = file.to_rust_string_lossy(scope);
    counters::plan_for_name(scope, &file)
}

fn call<'s>(
    scope: &mut PinScope<'s, '_>,
    site: Local<Object>,
    key: &str,
) -> Option<Local<'s, Value>> {
    let name = v8::String::new(scope, key)?;
    let method = Local::<v8::Function>::try_from(site.get(scope, name.into())?).ok()?;
    method.call(scope, site.into(), &[])
}

fn number(scope: &mut PinScope, site: Local<Object>, key: &str) -> Option<u32> {
    let value = call(scope, site, key)?;
    value
        .is_uint32()
        .then(|| value.uint32_value(scope))
        .flatten()
}

fn restore_site(scope: &mut PinScope, site: Local<Object>, plan: &Plan) -> Option<()> {
    let line = number(scope, site, "getLineNumber")?;
    let col = number(scope, site, "getColumnNumber")?;
    let (delta, absolute) = plan.corrections(line, col);
    let position = number(scope, site, "getPosition").map(|pos| pos.saturating_sub(absolute));
    if counters::precise(scope)
        && position.is_some_and(|pos| !plan.matches_position(line, col - delta, pos))
    {
        return None;
    }
    restore_column(scope, site, line, col, delta)?;
    if let Some(pos) = position {
        set_number(scope, site, "getPosition", pos);
    }
    restore_enclosing(scope, site, plan)
}

fn restore_column(
    scope: &mut PinScope,
    site: Local<Object>,
    line: u32,
    col: u32,
    delta: u32,
) -> Option<()> {
    if delta == 0 {
        return Some(());
    }
    let text = site.to_string(scope)?.to_rust_string_lossy(scope);
    let fixed = text.replacen(
        &format!(":{line}:{col}"),
        &format!(":{line}:{}", col - delta),
        1,
    );
    let fixed = v8::String::new(scope, &fixed)?;
    constant(scope, site, "toString", fixed.into());
    set_number(scope, site, "getColumnNumber", col - delta);
    Some(())
}

fn restore_enclosing(scope: &mut PinScope, site: Local<Object>, plan: &Plan) -> Option<()> {
    let line = number(scope, site, "getEnclosingLineNumber")?;
    let col = number(scope, site, "getEnclosingColumnNumber")?;
    let (delta, _) = plan.corrections(line, col);
    if delta != 0 {
        set_number(scope, site, "getEnclosingColumnNumber", col - delta);
    }
    Some(())
}

fn set_number(scope: &mut PinScope, site: Local<Object>, key: &str, number: u32) {
    let value = v8::Integer::new_from_unsigned(scope, number);
    constant(scope, site, key, value.into());
}

fn constant(scope: &mut PinScope, site: Local<Object>, key: &str, value: Local<Value>) {
    let key = v8::String::new(scope, key).unwrap();
    if let Some(function) = v8::Function::builder(return_value).data(value).build(scope) {
        site.define_own_property(
            scope,
            key.into(),
            function.into(),
            v8::PropertyAttribute::DONT_ENUM,
        );
    }
}

fn return_value(
    _scope: &mut PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    rv.set(args.data());
}
