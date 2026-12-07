//! List built-in functions (`length`, `nth`, `set-nth`, `join`, `append`,
//! `index`, `list-separator`).
//!
//! A non-list value behaves as a single-element list (length 1); the empty
//! list `()` has length 0. Sass indexes lists 1-based, with negative indices
//! counting back from the end. Shared argument helpers live in the parent
//! module: `super::{arg, require, num, as_color, channel, clamp01}`. Return
//! `Some(Ok(..))`/`Some(Err(..))` for a name this family owns, or `None` to
//! let the next family try.

use crate::error::Error;
use crate::scanner::Pos;
use crate::value::{List, ListSep, Number, SassStr, Value};
use std::borrow::Cow;
use std::rc::Rc;

/// The names the list family owns by name (the single source of truth,
/// mirroring the `try_call` match arms below). `length`/`nth` are list-owned:
/// the map family only claims them when the first argument is a map, so they
/// belong here (and are absent from [`super::map::NAMES`]).
pub(super) const NAMES: &[&str] = &[
    "length",
    "nth",
    "set-nth",
    "join",
    "append",
    "index",
    "list-separator",
    "is-bracketed",
    "zip",
];

pub(super) fn try_call(
    name: &str,
    pos_args: &[Value],
    named: &[(String, Value)],
    pos: Pos,
) -> Option<Result<Value, Error>> {
    Some(match name {
        "length" => fn_length(pos_args, named, pos),
        "nth" => fn_nth(pos_args, named, pos),
        "set-nth" => fn_set_nth(pos_args, named, pos),
        "join" => fn_join(pos_args, named, pos),
        "append" => fn_append(pos_args, named, pos),
        "index" => fn_index(pos_args, named, pos),
        "list-separator" => fn_list_separator(pos_args, named, pos),
        "is-bracketed" => fn_is_bracketed(pos_args, named, pos),
        "zip" => fn_zip(pos_args),
        _ => return None,
    })
}

/// Dispatch a `sass:list` member that has no global alias (`slash`). Returns
/// `None` for any other member so the caller can report it as undefined.
pub(super) fn call_module_member(member: &str, pos_args: &[Value], pos: Pos) -> Option<Result<Value, Error>> {
    Some(match member {
        "slash" => fn_slash(pos_args, pos),
        _ => return None,
    })
}

/// `list.slash($elements...)`: a slash-separated list of the arguments
/// (e.g. `list.slash(1, 2, 3)` → `1 / 2 / 3`). dart-sass requires at least two
/// elements.
fn fn_slash(pos_args: &[Value], pos: Pos) -> Result<Value, Error> {
    // Both the wording and the ORDER were wrong here: this said
    // `No arguments named ($x).`, which is no sentence dart produces, and it
    // said it before the element count. dart answers `list.slash(1, $x: 2)`
    // with `At least two elements are required.` and only
    // `list.slash(1, 2, $x: 3)` with `No parameter named $x.` (#62).
    if pos_args.len() < 2 {
        return Err(Error::at("At least two elements are required.".to_string(), pos));
    }
    Ok(Value::List(List {
        items: pos_args.to_vec().into(),
        sep: ListSep::Slash,
        bracketed: false,
        keywords: None,
    }))
}

/// Borrow a value as a list of elements and its separator. A list yields its
/// own items and separator; a map yields its entries as `key value` space
/// lists (comma-separated); any other value (including `null`) is a
/// single-element list. dart-sass reports a lone non-list as space-separated.
///
/// A list is borrowed, never copied: reading one element (`nth`, `index`) must
/// not cost the whole list, and a builtin that returns a new list collects its
/// result straight into one `Rc<[Value]>` (see [`collect_items`]) instead of
/// copying the source into a `Vec` and then copying that `Vec` again.
fn as_items(v: &Value) -> (Cow<'_, [Value]>, ListSep) {
    match v {
        Value::List(l) => (Cow::Borrowed(&l.items), l.sep),
        Value::Map(m) => {
            let items = m
                .entries
                .iter()
                .map(|(k, val)| {
                    Value::List(List {
                        items: vec![k.clone(), val.clone()].into(),
                        sep: ListSep::Space,
                        bracketed: false,
                        keywords: None,
                    })
                })
                .collect();
            (Cow::Owned(items), ListSep::Comma)
        }
        other => (Cow::Owned(vec![other.clone()]), ListSep::Space),
    }
}

/// Collect a builtin's result list into its shared buffer in one allocation of
/// exactly the final length. `Rc<[T]>: FromIterator` sizes the allocation up
/// front only for an exact-size (`TrustedLen`) iterator such as `cloned`,
/// `chain` and `once` over slices; anything else collects into a `Vec` first
/// and then copies it, so keep the iterator to those adapters.
fn collect_items<I: Iterator<Item = Value>>(items: I) -> Rc<[Value]> {
    items.collect()
}

/// The element count of a value treated as a list.
fn list_len(v: &Value) -> usize {
    match v {
        Value::List(l) => l.items.len(),
        _ => 1,
    }
}

fn unitless(value: f64) -> Value {
    Value::Number(Number::unitless(value))
}

/// Resolve a 1-based (possibly negative) Sass index against a list of `len`
/// elements into a 0-based offset, erroring exactly like dart-sass on a
/// non-integer, zero, or out-of-range index. `$n` may carry a unit, which is
/// ignored (matching dart-sass).
fn resolve_index(
    params: &[&str],
    pos_args: &[Value],
    named: &[(String, Value)],
    i: usize,
    len: usize,
    pos: Pos,
) -> Result<usize, Error> {
    let v = super::require(params, pos_args, named, i, pos)?;
    let pname = params.get(i).copied().unwrap_or("");
    let raw = match v {
        Value::Number(n) => n.value,
        other => {
            return Err(Error::at(
                format!("${pname}: {} is not a number.", other.to_inspect_message()),
                pos,
            ))
        }
    };
    if raw.fract() != 0.0 {
        return Err(Error::at(
            format!("${pname}: {} is not an int.", crate::value::fmt_num(raw, false)),
            pos,
        ));
    }
    let index = raw as i64;
    if index == 0 {
        return Err(Error::at(format!("${pname}: List index may not be 0."), pos));
    }
    let len_i = len as i64;
    if index.abs() > len_i {
        return Err(Error::at(
            format!(
                "${pname}: Invalid index {} for a list with {} element{}.",
                crate::value::fmt_num(raw, false),
                len,
                if len == 1 { "" } else { "s" }
            ),
            pos,
        ));
    }
    // Map 1-based / negative index to a 0-based offset.
    let zero_based = if index > 0 { index - 1 } else { len_i + index };
    Ok(zero_based as usize)
}

/// Parse a `$separator` argument into a concrete `ListSep`, or `None` for the
/// keyword `auto`. Accepts `space`/`comma`/`slash`.
fn parse_separator(v: &Value, pos: Pos) -> Result<Option<ListSep>, Error> {
    if let Value::Str(SassStr { text, .. }) = v {
        match text.as_ref() {
            "auto" => return Ok(None),
            "comma" => return Ok(Some(ListSep::Comma)),
            "space" => return Ok(Some(ListSep::Space)),
            "slash" => return Ok(Some(ListSep::Slash)),
            _ => {}
        }
    }
    Err(Error::at(
        "$separator: Must be \"space\", \"comma\", \"slash\", or \"auto\".",
        pos,
    ))
}

/// `length($list)`: the unitless element count.
fn fn_length(pos_args: &[Value], named: &[(String, Value)], pos: Pos) -> Result<Value, Error> {
    super::check_arity(1, pos_args, named, pos)?;
    let v = super::require(&["list"], pos_args, named, 0, pos)?;
    Ok(unitless(list_len(v) as f64))
}

/// `nth($list, $n)`: the element at the 1-based (negative-from-end) index.
fn fn_nth(pos_args: &[Value], named: &[(String, Value)], pos: Pos) -> Result<Value, Error> {
    let params = ["list", "n"];
    super::check_arity(params.len(), pos_args, named, pos)?;
    let list = super::require(&params, pos_args, named, 0, pos)?;
    let (items, _) = as_items(list);
    let idx = resolve_index(&params, pos_args, named, 1, items.len(), pos)?;
    items
        .get(idx)
        .cloned()
        .ok_or_else(|| Error::at("Internal index error.", pos))
}

/// `set-nth($list, $n, $value)`: a copy of the list with one element replaced,
/// preserving the original separator.
fn fn_set_nth(pos_args: &[Value], named: &[(String, Value)], pos: Pos) -> Result<Value, Error> {
    let params = ["list", "n", "value"];
    super::check_arity(params.len(), pos_args, named, pos)?;
    let list = super::require(&params, pos_args, named, 0, pos)?;
    let (src, sep) = as_items(list);
    let idx = resolve_index(&params, pos_args, named, 1, src.len(), pos)?;
    let value = super::require(&params, pos_args, named, 2, pos)?;
    let items = collect_items(
        src.iter()
            .enumerate()
            .map(|(i, v)| if i == idx { value } else { v })
            .cloned(),
    );
    // `set-nth` preserves the source list's bracketing (dart-sass).
    let bracketed = matches!(list, Value::List(l) if l.bracketed);
    Ok(Value::List(List::new(items, sep, bracketed)))
}

/// The "settled" separator of a value, or `None` when undecided. A non-empty
/// `List` value carries its own separator; a bare value defaults to space.
/// An empty list is normally undecided (dart-sass defaults it to space), but an
/// empty *comma* list is one that was deliberately built comma-separated
/// (e.g. the result of `map.keys(())`/`map.values(())`), so its separator is
/// settled to comma — a literal empty `()` is stored space-separated and stays
/// undecided.
fn settled_sep(v: &Value) -> Option<ListSep> {
    match v {
        // A list with a real (non-undecided) separator is settled, even when
        // empty or single-element — the separator is an explicit choice that
        // `list.join`/`list.append` must honour.
        Value::List(l) if l.sep != ListSep::Undecided => Some(l.sep),
        // A non-empty map behaves as a comma-separated list of its entries.
        Value::Map(m) if !m.entries.is_empty() => Some(ListSep::Comma),
        // An undecided list, or a bare value, has no settled separator.
        _ => None,
    }
}

/// `join($list1, $list2, $separator: auto, $bracketed: auto)`: concatenated
/// list. With `auto`, the separator is list1's settled separator (or list2's
/// when list1 has none), defaulting to space when neither is settled. The
/// `$bracketed` flag defaults to list1's bracketing (`auto`), or is forced
/// true/false by a truthy/falsey argument.
fn fn_join(pos_args: &[Value], named: &[(String, Value)], pos: Pos) -> Result<Value, Error> {
    let params = ["list1", "list2", "separator", "bracketed"];
    super::check_arity(params.len(), pos_args, named, pos)?;
    let list1 = super::require(&params, pos_args, named, 0, pos)?;
    let list2 = super::require(&params, pos_args, named, 1, pos)?;
    let (items1, _) = as_items(list1);
    let (items2, _) = as_items(list2);

    let sep = match super::arg(&params, pos_args, named, 2) {
        Some(v) => match parse_separator(v, pos)? {
            Some(s) => s,
            None => join_auto_separator(list1, list2),
        },
        None => join_auto_separator(list1, list2),
    };

    // `$bracketed`: `auto` (default) inherits list1's brackets; any other value
    // is truthy/falsey.
    let bracketed = match super::arg(&params, pos_args, named, 3) {
        None => matches!(list1, Value::List(l) if l.bracketed),
        Some(Value::Str(s)) if !s.quoted && &*s.text == "auto" => {
            matches!(list1, Value::List(l) if l.bracketed)
        }
        Some(v) => v.is_truthy(),
    };

    let items = collect_items(items1.iter().chain(items2.iter()).cloned());
    Ok(Value::List(List::new(items, sep, bracketed)))
}

/// `join`'s `auto` rule: list1's settled separator, else list2's, else space.
/// `join` always yields a *decided* separator (dart-sass), so even
/// `join((), ())` is space-separated, not undecided.
fn join_auto_separator(list1: &Value, list2: &Value) -> ListSep {
    settled_sep(list1)
        .or_else(|| settled_sep(list2))
        .unwrap_or(ListSep::Space)
}

/// `append($list, $val, $separator: auto)`: the list with `$val` appended.
/// With `auto`, the existing list's settled separator is kept, defaulting to
/// space for a bare value or empty list.
fn fn_append(pos_args: &[Value], named: &[(String, Value)], pos: Pos) -> Result<Value, Error> {
    let params = ["list", "val", "separator"];
    super::check_arity(params.len(), pos_args, named, pos)?;
    let list = super::require(&params, pos_args, named, 0, pos)?;
    let val = super::require(&params, pos_args, named, 1, pos)?.clone();
    let (src, _) = as_items(list);

    let sep = match super::arg(&params, pos_args, named, 2) {
        Some(v) => match parse_separator(v, pos)? {
            Some(s) => s,
            None => settled_sep(list).unwrap_or(ListSep::Space),
        },
        None => settled_sep(list).unwrap_or(ListSep::Space),
    };
    // `append` keeps the source list's bracketing (dart-sass).
    let bracketed = matches!(list, Value::List(l) if l.bracketed);

    let items = collect_items(src.iter().cloned().chain(std::iter::once(val)));
    Ok(Value::List(List::new(items, sep, bracketed)))
}

/// `index($list, $value)`: the 1-based position of the first element equal to
/// `$value` (by Sass `==`), or `null` when absent.
fn fn_index(pos_args: &[Value], named: &[(String, Value)], pos: Pos) -> Result<Value, Error> {
    let params = ["list", "value"];
    super::check_arity(params.len(), pos_args, named, pos)?;
    let list = super::require(&params, pos_args, named, 0, pos)?;
    let value = super::require(&params, pos_args, named, 1, pos)?;
    let (items, _) = as_items(list);
    match items.iter().position(|item| item.sass_eq(value)) {
        Some(i) => Ok(unitless((i + 1) as f64)),
        None => Ok(Value::Null),
    }
}

/// `list-separator($list)`: the unquoted keyword `comma` or `space`. An empty
/// list or a bare value is "undecided" and reports `space`.
fn fn_list_separator(pos_args: &[Value], named: &[(String, Value)], pos: Pos) -> Result<Value, Error> {
    super::check_arity(1, pos_args, named, pos)?;
    let v = super::require(&["list"], pos_args, named, 0, pos)?;
    // A bare value or empty list is "undecided", which dart-sass reports as
    // space; otherwise the list's own separator is authoritative.
    let sep = settled_sep(v).unwrap_or(ListSep::Space);
    let text = match sep {
        ListSep::Comma => "comma",
        ListSep::Space | ListSep::Undecided => "space",
        ListSep::Slash => "slash",
    };
    Ok(Value::Str(SassStr {
        text: text.into(),
        quoted: false,
    }))
}

/// `is-bracketed($list)`: `true` when the list was written with square
/// brackets. A bare value or an empty/non-bracketed list reports `false`.
fn fn_is_bracketed(pos_args: &[Value], named: &[(String, Value)], pos: Pos) -> Result<Value, Error> {
    super::check_arity(1, pos_args, named, pos)?;
    let v = super::require(&["list"], pos_args, named, 0, pos)?;
    let bracketed = matches!(v, Value::List(l) if l.bracketed);
    Ok(Value::Bool(bracketed))
}

/// `zip($lists...)`: combine corresponding elements of each list into a
/// comma-separated list of space-separated sublists, truncating to the
/// shortest input. With a single element per row the row is that bare value;
/// when any input is empty (length 0) the result is the empty list.
fn fn_zip(pos_args: &[Value]) -> Result<Value, Error> {
    let lists: Vec<Cow<'_, [Value]>> = pos_args.iter().map(|v| as_items(v).0).collect();
    let rows = lists.iter().map(|l| l.len()).min().unwrap_or(0);
    let out = collect_items((0..rows).map(|i| {
        Value::List(List {
            items: collect_items(lists.iter().map(|l| l[i].clone())),
            sep: ListSep::Space,
            bracketed: false,
            keywords: None,
        })
    }));
    Ok(Value::List(List {
        items: out,
        sep: ListSep::Comma,
        bracketed: false,
        keywords: None,
    }))
}

