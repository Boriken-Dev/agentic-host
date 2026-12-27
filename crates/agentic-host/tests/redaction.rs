//! A form's copy of a request hides each variable's value, and takes each one back to the variable it belongs to.

use agentic_host::guatiao::Alloc;
use agentic_host::guatiao::schema::{Schema, SchemaRef, inline_refs, redact, unredact};
use agentic_host::guatiao::{FromValue, ToValue};
use agentic_host::model::{EnvVar, ExecStart, TerminalOpen};

/// Redacts `stored`, lets `edit` change the copy, and takes the secrets back.
fn edited<T: Schema + ToValue + FromValue>(stored: &T, edit: impl FnOnce(&mut T)) -> T {
    let schema = T::schema_in(Alloc::rust()).expect("a model describes itself");
    let schema = inline_refs(&schema).expect("references resolve");
    let schema = SchemaRef::new(&schema).expect("a schema");
    let stored = stored.to_value_in(Alloc::rust()).expect("a value");
    let shown = redact(schema, &stored, "***").expect("redacted");
    let mut form = T::from_value(&shown).expect("reads back");
    edit(&mut form);
    let form = form.to_value_in(Alloc::rust()).expect("a value");
    let restored = unredact(schema, &form, &stored, "***").expect("restored");
    T::from_value(&restored).expect("reads back")
}

fn two() -> [EnvVar; 2] {
    [EnvVar::set("FIRST", "one"), EnvVar::set("SECOND", "two")]
}

fn values(env: &[EnvVar]) -> Vec<(&str, &str)> {
    env.iter()
        .map(|variable| {
            let value = variable.value.as_ref().map_or("", |v| v.expose().as_str());
            (variable.name.as_str(), value)
        })
        .collect()
}

#[test]
fn a_variable_keeps_its_own_value_when_the_one_before_it_is_removed() {
    let [first, second] = two();
    let start = ExecStart::argv(["true"])
        .env(first.clone())
        .env(second.clone());
    let kept = edited(&start, |form| {
        form.env.remove(0);
    });
    assert_eq!(values(&kept.env), [("SECOND", "two")]);

    let open = TerminalOpen::default().env(first).env(second);
    let kept = edited(&open, |form| {
        form.env.remove(0);
    });
    assert_eq!(values(&kept.env), [("SECOND", "two")]);
}
