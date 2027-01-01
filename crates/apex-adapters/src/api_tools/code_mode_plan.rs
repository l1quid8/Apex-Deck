//! Bounded data expressions for Code Mode. No I/O or executable model code.
use serde_json::{json, Map, Number, Value};
use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::HashMap;

pub(super) const VALUE_MAX: usize = 1_048_576;
pub(super) const OUTPUT_MAX: usize = 16_384;

/// Most child calls one batch may run, however its plan spells them.
pub(super) const CALLS_MAX: usize = 128;
pub(super) const PIPE_MAX: usize = 8;
const GROUPS_MAX: usize = 128;

/// Why a call has no result. Fixed words only: a child's own error text may
/// hold private content, so it stays with its visible work step.
pub(super) const REFUSED: &str = "was refused permission";
pub(super) const FAILED: &str = "failed";
pub(super) const BLOCKED: &str = "was blocked";
pub(super) const TOO_LARGE: &str = "returned more than one batch may keep";

/// Each call that has run or been skipped: its result, or why there is none.
pub(super) type Results = HashMap<String, Result<Value, &'static str>>;

pub(super) struct Call<'a> {
    pub id: &'a str,
    pub tool: &'a str,
    pub args: &'a Value,
    /// A list to walk. The call runs once per item, with `$item` in its
    /// args standing for that item, so a plan stays short however many
    /// files it covers.
    pub for_each: Option<&'a Value>,
}

pub(super) struct Plan<'a> {
    pub stages: Vec<Vec<Call<'a>>>,
    pub output: &'a Value,
}

pub(super) fn check_size(value: &Value) -> Result<(), String> {
    if value.to_string().len() > 65_536 {
        return Err("plan exceeds 64KiB".into());
    }
    Ok(())
}

pub(super) fn validate(value: &Value) -> Result<Plan<'_>, String> {
    check_size(value)?;
    let stages = value["stages"]
        .as_array()
        .filter(|v| !v.is_empty())
        .ok_or("stages must be a nonempty array of arrays")?;
    let output = value.get("output").ok_or("output expression is required")?;
    // Index declarations up front so a forward reference can identify the
    // producer's stage even when it is written after the consumer.
    let mut declarations = HashMap::new();
    for (index, stage) in stages.iter().enumerate() {
        for call in stage.as_array().into_iter().flatten() {
            if call["id"]
                .as_str()
                .is_some_and(|id| declarations.insert(id, index).is_some())
            {
                return Err("duplicate call id".into());
            }
        }
    }
    let mut count = 0;
    let mut validated = Vec::new();
    for (index, stage) in stages.iter().enumerate() {
        let stage = stage.as_array().ok_or_else(|| format!(
            "stages[{index}] must be an array of calls. Use stages=[[{{id,tool,args}}]], not stages=[{{id,tool,args}}]"
        ))?;
        if stage.is_empty() {
            return Err(format!("stages[{index}] must not be empty"));
        }
        let mut calls = Vec::new();
        for call in stage {
            let for_each = call.get("forEach");
            // A written-out list is counted now; one that only exists at run
            // time is held to the same limit when it is expanded. Empty lists
            // still occupy a plan/trace slot, so they cannot bypass the cap.
            count += for_each.and_then(Value::as_array).map_or(1, |items| items.len().max(1));
            if count > CALLS_MAX {
                return Err("at most 128 calls are allowed, counting every forEach item".into());
            }
            let id = call["id"]
                .as_str()
                .filter(|id| valid_id(id))
                .ok_or("call id must be 1-40 lowercase letters, digits, underscores or hyphens")?;
            let tool = call["tool"]
                .as_str()
                .filter(|name| super::TOOLS.contains(name))
                .ok_or("unknown tool; only the six documented file tools are allowed")?;
            if matches!(tool, "write_file" | "edit_file") && stage.len() != 1 {
                return Err("writes require an isolated stage".into());
            }
            let args = call
                .get("args")
                .filter(|a| a.is_object())
                .ok_or("call args must be an object")?;
            if let Some(list) = for_each {
                if matches!(tool, "write_file" | "edit_file") {
                    return Err("forEach is for read tools; give each write its own stage".into());
                }
                let yields_list = list.is_array()
                    || list.get("$ref").is_some()
                    || list.get("$collect").is_some();
                if !yields_list {
                    return Err("forEach must be an array, or a $ref/$collect expression that yields one".into());
                }
                validate_expression(list, &declarations, index, 0, false)
                    .map_err(|why| format!("stages[{index}] call \"{id}\" forEach: {why}"))?;
            }
            validate_expression(args, &declarations, index, 0, for_each.is_some())
                .map_err(|why| format!("stages[{index}] call \"{id}\" args: {why}"))?;
            calls.push(Call {
                id,
                tool,
                args,
                for_each,
            });
        }
        validated.push(calls);
    }
    validate_expression(output, &declarations, stages.len(), 0, false)
        .map_err(|why| format!("output: {why}"))?;
    Ok(Plan {
        stages: validated,
        output,
    })
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 40
        && id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_' || c == b'-')
}

fn validate_path(path: Option<&Value>) -> Result<(), String> {
    let Some(path) = path else {
        return Ok(());
    };
    let path = path
        .as_array()
        .filter(|v| v.len() <= 16)
        .ok_or("reference path must have at most 16 keys")?;
    if path
        .iter()
        .any(|k| !k.is_string() && !k.is_i64() && !k.is_u64())
    {
        return Err("reference path keys must be strings or integers".into());
    }
    Ok(())
}

fn validate_expression(
    value: &Value,
    declarations: &HashMap<&str, usize>,
    stage: usize,
    depth: usize,
    item: bool,
) -> Result<(), String> {
    if depth > 32 {
        return Err("expression depth exceeds 32".into());
    }
    if let Some(marker) = value.get("$item") {
        if !item {
            return Err("$item is only valid inside the args of a call that has forEach".into());
        }
        if marker != &Value::Bool(true) {
            return Err("write the current forEach item as {\"$item\":true}".into());
        }
        return validate_path(value.get("path"));
    }
    if value.get("$ref").is_some() && value.get("$collect").is_some() {
        return Err("an expression cannot contain both $ref and $collect".into());
    }
    if let Some(reference) = value.get("$ref") {
        let reference = reference.as_str().filter(|id| valid_id(id)).ok_or(
            "$ref must be a call id of 1-40 lowercase letters, digits, underscores or hyphens",
        )?;
        let Some(producer) = declarations.get(reference) else {
            return Err(format!(
                "$ref \"{reference}\" names no call. Use an id declared in stages"
            ));
        };
        if *producer >= stage {
            return Err(format!("$ref \"{reference}\" is declared in stages[{producer}]. Put its call in an earlier stage than the consumer. Calls in the same stage run independently"));
        }
        validate_path(value.get("path"))?;
        return validate_pipe(value.get("pipe"));
    }
    if let Some(collection) = value.get("$collect") {
        let collection = collection
            .as_array()
            .filter(|v| v.len() <= 128)
            .ok_or("$collect must be an array of at most 128 expressions")?;
        validate_pipe(value.get("pipe"))?;
        for child in collection {
            validate_expression(child, declarations, stage, depth + 1, item)?;
        }
    } else {
        match value {
            Value::Array(values) => {
                for child in values {
                    validate_expression(child, declarations, stage, depth + 1, item)?;
                }
            }
            Value::Object(values) => {
                for child in values.values() {
                    validate_expression(child, declarations, stage, depth + 1, item)?;
                }
            }
            _ => (),
        }
    }
    Ok(())
}

fn validate_pipe(pipe: Option<&Value>) -> Result<(), String> {
    let Some(pipe) = pipe else {
        return Ok(());
    };
    let pipe = pipe
        .as_array()
        .filter(|v| v.len() <= PIPE_MAX)
        .ok_or_else(|| format!("pipe must be an array of at most {PIPE_MAX} filters"))?;
    for op in pipe {
        if op.get("requireMatch").is_some_and(|v| !v.is_boolean() ||
            !matches!(op["op"].as_str(), Some("lines" | "jsonLines"))) {
            return Err("requireMatch must be a boolean on lines or jsonLines".into());
        }
        match op["op"].as_str() {
            Some("jsonLines") => {
                if !op["prefix"].is_string() {
                    return Err("jsonLines needs a literal prefix (empty string for JSONL)".into());
                }
                if let Some(keys) = op.get("requireFields") {
                    if keys.as_array().is_none_or(|fields| {
                        fields.len() > 8 || fields.iter().any(|k| k.as_str().is_none_or(str::is_empty))
                    }) {
                        return Err("requireFields must list at most 8 nonempty field names".into());
                    }
                }
            }
            Some("latestBy") => {
                if op["field"].as_str().is_none_or(str::is_empty)
                    || op["order"].as_str().is_none_or(str::is_empty)
                    || op.as_object().is_none_or(|fields| fields.len() != 3)
                {
                    return Err("use {op:latestBy,field:keyName,order:numericField}".into());
                }
            }
            Some("stats") => {
                if op.get("field").is_some_and(|v| v.as_str().is_none_or(str::is_empty))
                    || op.as_object().is_none_or(|fields| fields.keys().any(|k| !matches!(k.as_str(), "op" | "field")))
                {
                    return Err("use {op:stats} for count or {op:stats,field:name} for count and total".into());
                }
            }
            Some("fieldEquals") => {
                if op["field"].as_str().is_none_or(str::is_empty)
                    || !op
                        .get("value")
                        .is_some_and(|v| !v.is_array() && !v.is_object())
                {
                    return Err("fieldEquals requires a field name and a scalar value".into());
                }
            }
            Some("fieldCompare") => {
                if op["field"].as_str().is_none_or(str::is_empty)
                    || !matches!(op["cmp"].as_str(), Some("gt" | "gte" | "lt" | "lte"))
                    || !op["value"].is_number()
                    || op.as_object().is_some_and(|fields| fields.len() != 4)
                {
                    return Err("use {op:fieldCompare,field:name,cmp:gt|gte|lt|lte,value:number}".into());
                }
            }
            Some("groupBy") => {
                if op["field"].as_str().is_none_or(str::is_empty)
                    || op.get("sum").is_some_and(|field| field.as_str().is_none_or(str::is_empty))
                    || op.as_object().is_some_and(|fields| fields.keys().any(|k| !matches!(k.as_str(), "op" | "field" | "sum")))
                {
                    return Err("use {op:groupBy,field:name} for counts. Add sum:name for a numeric total per group".into());
                }
            }
            Some("pick") => {
                if op["fields"]
                    .as_array()
                    .filter(|v| v.len() <= 32 && v.iter().all(Value::is_string))
                    .is_none()
                {
                    return Err("pick requires at most 32 string fields".into());
                }
            }
            Some("sum") => {
                if op.get("field").is_some_and(|v| !v.is_string()) {
                    return Err("sum field must be a string".into());
                }
            }
            Some("length" | "lines") => (),
            _ => return Err("unknown filter; use lines, jsonLines, latestBy, fieldEquals, fieldCompare, groupBy, pick, stats, sum or length".into()),
        }
    }
    Ok(())
}

fn bounded(value: Value) -> Result<Value, String> {
    if value.to_string().len() > VALUE_MAX {
        Err("intermediate value is over 1MiB; filter it further".into())
    } else {
        Ok(value)
    }
}

// Check each appended value before building a potentially multiplied collection.
fn account(total: &mut usize, value: &Value) -> Result<(), String> {
    *total += value.to_string().len() + 1;
    if *total > VALUE_MAX {
        Err("intermediate value is over 1MiB; filter it further".into())
    } else {
        Ok(())
    }
}

/// What a value is, for an error. Never the value: results may be private.
fn kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "text",
        Value::Array(_) => "a list",
        Value::Object(_) => "an object",
    }
}

fn follow<'a>(mut selected: &'a Value, path: Option<&Value>) -> Result<&'a Value, String> {
    for key in path.and_then(Value::as_array).into_iter().flatten() {
        selected = field(selected, key)?;
    }
    Ok(selected)
}

/// Work an expression out. `item` is the current forEach item, when the
/// expression is the args of a call that walks a list.
pub(super) fn resolve(
    value: &Value,
    results: &Results,
    item: Option<&Value>,
) -> Result<Value, String> {
    if value.get("$item").is_some() {
        let item = item.ok_or("$item is only available inside forEach args")?;
        return bounded(follow(item, value.get("path"))?.clone());
    }
    if let Some(reference) = value.get("$ref") {
        let id = reference.as_str().ok_or("invalid reference")?;
        let selected = match results.get(id) {
            Some(Ok(selected)) => selected,
            Some(Err(why)) => return Err(format!("call \"{id}\" {why}, so its result is unavailable")),
            None => return Err(format!("call \"{id}\" did not run, so its result is unavailable")),
        };
        let selected = follow(selected, value.get("path"))?;
        return pipe(selected, value.get("pipe")).map_err(|why| format!("$ref \"{id}\": {why}"));
    }
    if let Some(collection) = value.get("$collect").and_then(Value::as_array) {
        let collected = resolve_array(collection, results, item)?;
        return pipe(&collected, value.get("pipe")).map_err(|why| format!("$collect: {why}"));
    }
    match value {
        Value::Array(array) => resolve_array(array, results, item),
        Value::Object(object) => {
            let mut resolved = Map::new();
            let mut size = 2;
            for (key, child) in object {
                let child = resolve(child, results, item)?;
                size += json!(key).to_string().len() + 1;
                account(&mut size, &child)?;
                resolved.insert(key.clone(), child);
            }
            Ok(Value::Object(resolved))
        }
        _ => bounded(value.clone()),
    }
}

/// Work the output out part by part. An object or list written out in the
/// plan is a set of independent parts: one that cannot be worked out becomes
/// null and is recorded in `lost` with where it was and why, and the rest
/// are returned. A `$ref` or `$collect` is one part, all or nothing, so a
/// filter never totals a list with a hole in it.
pub(super) fn resolve_output(
    value: &Value,
    results: &Results,
    lost: &mut Vec<(String, String)>,
) -> Result<Value, String> {
    let whole = !(value.is_array() || value.is_object()) || is_expression(value);
    if whole {
        return resolve(value, results, None);
    }
    parts(value, results, "output", lost, &mut 0)
}

fn is_expression(value: &Value) -> bool {
    ["$ref", "$collect", "$item"].iter().any(|key| value.get(key).is_some())
}

fn parts(
    value: &Value,
    results: &Results,
    at: &str,
    lost: &mut Vec<(String, String)>,
    size: &mut usize,
) -> Result<Value, String> {
    let part = if is_expression(value) {
        resolve(value, results, None).unwrap_or_else(|why| {
            lost.push((at.to_owned(), why));
            Value::Null
        })
    } else {
        match value {
            Value::Array(values) => {
                let mut resolved = Vec::new();
                for (index, child) in values.iter().enumerate() {
                    resolved.push(parts(child, results, &format!("{at}[{index}]"), lost, size)?);
                }
                return Ok(Value::Array(resolved));
            }
            Value::Object(values) => {
                let mut resolved = Map::new();
                for (key, child) in values {
                    let child = parts(child, results, &format!("{at}.{key}"), lost, size)?;
                    resolved.insert(key.clone(), child);
                }
                return Ok(Value::Object(resolved));
            }
            other => other.clone(),
        }
    };
    // Stop as soon as the parts together are too big to return, before
    // many individually bounded values pile up.
    *size += part.to_string().len();
    if *size > OUTPUT_MAX {
        return Err("the output is over 16KiB; filter it further".into());
    }
    Ok(part)
}

fn resolve_array(
    values: &[Value],
    results: &Results,
    item: Option<&Value>,
) -> Result<Value, String> {
    let mut resolved = Vec::new();
    let mut size = 2;
    for child in values {
        let child = resolve(child, results, item)?;
        account(&mut size, &child)?;
        resolved.push(child);
    }
    Ok(Value::Array(resolved))
}

fn field<'a>(value: &'a Value, key: &Value) -> Result<&'a Value, String> {
    match value {
        Value::Object(map) => {
            let key = key
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| key.to_string());
            map.get(&key).ok_or_else(|| format!("no field \"{key}\""))
        }
        Value::Array(array) => {
            let index = key
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .or_else(|| key.as_str()?.parse::<usize>().ok())
                .ok_or_else(|| format!("{key} is not a list position"))?;
            array.get(index).ok_or_else(|| format!("the list has no position {index}"))
        }
        other => Err(format!("cannot look up {key} in {}", kind(other))),
    }
}

/// Run the filters left to right. A failure names its filter and says what
/// it was given, so the plan can be corrected in one go.
fn pipe(value: &Value, operations: Option<&Value>) -> Result<Value, String> {
    // A forEach result can be far larger than one value may be; the first
    // filter reads it in place and every later value is bounded.
    let mut current: Option<Value> = None;
    for op in operations.and_then(Value::as_array).into_iter().flatten() {
        let name = op["op"].as_str().unwrap_or("unknown");
        let next = filter(current.as_ref().unwrap_or(value), op)
            .map_err(|why| format!("{name} filter: {why}"))?;
        current = Some(next);
    }
    match current {
        Some(value) => bounded(value),
        // Measure before copying: an unfiltered forEach result may be large.
        None if value.to_string().len() > VALUE_MAX => {
            Err("the value is over 1MiB; add filters to cut it down".into())
        }
        None => Ok(value.clone()),
    }
}

/// The texts a line filter reads: one text, or every text of a forEach
/// result, which then gives one flat list across all of its items.
fn texts(value: &Value) -> Result<Vec<&str>, String> {
    match value {
        Value::String(text) => Ok(vec![text]),
        Value::Array(items) => items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                item.as_str().ok_or_else(|| {
                    format!("item {index} is {}; expected text or a list of texts", kind(item))
                })
            })
            .collect(),
        other => Err(format!("got {}; expected text or a list of texts", kind(other))),
    }
}

// JSON integers can exceed f64's exact range. For mixed operands compare
// the integral portion first; only a tie depends on the fractional portion.
fn compare_numbers(left: &Number, right: &Number) -> Ordering {
    fn integer_float(integer: i128, float: f64) -> Ordering {
        integer.cmp(&(float as i128)).then_with(|| {
            0.0_f64
                .partial_cmp(&float.fract())
                .expect("JSON numbers are finite")
        })
    }
    match (left.as_i128(), right.as_i128()) {
        (Some(a), Some(b)) => a.cmp(&b),
        (Some(a), None) => integer_float(a, right.as_f64().unwrap()),
        (None, Some(b)) => integer_float(b, left.as_f64().unwrap()).reverse(),
        (None, None) => left
            .as_f64()
            .unwrap()
            .partial_cmp(&right.as_f64().unwrap())
            .unwrap(),
    }
}

// At 2^53 a floating input can already be a rounded adjacent integer,
// e.g. 9007199254740993e0. Plain JSON integers retain their full range.
fn check_number(value: &Number) -> Result<(), String> {
    if value.is_f64() && value.as_f64().unwrap().abs() >= (1u64 << 53) as f64 {
        return Err("number outside the supported exact range; use i64 or u64 integers".into());
    }
    Ok(())
}

// serde_json hashes integers and floats separately. Normalize the lookup key
// only, keeping the first row's representation for display and further stages.
fn comparison_key(value: &Value) -> Result<Cow<'_, Value>, String> {
    if let Some(number) = value.as_number() {
        check_number(number)?;
        if number.is_f64() {
            let n = number.as_f64().unwrap();
            if n.fract() == 0.0 {
                // check_number restricts floats to the exact integer range.
                return Ok(Cow::Owned(Value::from(n as i64)));
            }
        }
    }
    Ok(Cow::Borrowed(value))
}

// Duplicate revisions can differ only in how JSON numbers were written,
// including inside nested payloads. A real payload difference is a conflict.
fn same_record(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter().all(|(k, v)| b.get(k).is_some_and(|other| same_record(v, other)))
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(v, other)| same_record(v, other))
        }
        (Value::Number(a), Value::Number(b)) => {
            check_number(a).is_ok() && check_number(b).is_ok() && compare_numbers(a, b).is_eq()
        }
        _ => left == right,
    }
}

// Add the canonical decimals of parsed JSON numbers with a checked i128
// coefficient. Keep integer-only rows allocation-free. Rounding a group
// subtotal before applying a threshold could change which groups qualify.
#[derive(Default)]
struct NumericTotal {
    coefficient: i128,
    places: u32,
}

impl NumericTotal {
    const RANGE: &'static str = "sum exceeds supported precision. Narrow the range or use integer units";

    fn add(&mut self, value: &Number) -> Result<(), String> {
        let (coefficient, places) = if let Some(n) = value.as_i128() {
            (n, 0)
        } else {
            check_number(value)?;
            // f64 Display uses decimal notation even for very small numbers.
            let text = value.as_f64().unwrap().to_string();
            let places = text.split_once('.').map_or(0, |(_, tail)| tail.len() as u32);
            (text.replace('.', "").parse::<i128>().map_err(|_| Self::RANGE)?, places)
        };
        if coefficient == 0 {
            return Ok(());
        }
        let scale = self.places.max(places);
        let align = |n: i128, from: u32| {
            if n == 0 || from == scale {
                return Ok(n);
            }
            let factor = 10_i128.checked_pow(scale - from).ok_or(Self::RANGE)?;
            n.checked_mul(factor).ok_or(Self::RANGE)
        };
        self.coefficient = align(self.coefficient, self.places)?
            .checked_add(align(coefficient, places)?)
            .ok_or(Self::RANGE)?;
        self.places = if self.coefficient == 0 { 0 } else { scale };
        while self.places > 0 && self.coefficient % 10 == 0 {
            self.coefficient /= 10;
            self.places -= 1;
        }
        Ok(())
    }

    fn finish(self) -> Result<Number, String> {
        if self.places == 0 {
            return Number::from_i128(self.coefficient)
                .ok_or_else(|| "the total is outside the supported JSON numeric range".into());
        }
        let places = self.places as usize;
        let mut exact = format!("{:0width$}", self.coefficient.unsigned_abs(), width = places + 1);
        exact.insert(exact.len() - places, '.');
        if self.coefficient < 0 {
            exact.insert(0, '-');
        }
        let result = exact.parse::<f64>().map_err(|_| Self::RANGE)?;
        if result.to_string() != exact {
            return Err(Self::RANGE.into());
        }
        Number::from_f64(result).ok_or_else(|| Self::RANGE.into())
    }
}

// Select across all files before applying row predicates. Keep only a
// reference to each winner. A tie at a superseded revision is irrelevant.
fn latest_rows(value: &Value, op: &Value) -> Result<Value, String> {
    let rows = value.as_array().ok_or("expected a list of rows")?;
    let key = op["field"].as_str().ok_or("invalid key")?;
    let order = op["order"].as_str().ok_or("invalid order field")?;
    let mut positions: HashMap<_, usize> = HashMap::new();
    let mut winners: Vec<(&Number, &Value, bool)> = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let id = row.get(key).filter(|id| id.is_string() || id.is_number() || id.is_boolean())
            .ok_or_else(|| format!("row {index}: expected a non-null scalar key"))?;
        let revision = row.get(order).and_then(Value::as_number)
            .ok_or_else(|| format!("row {index}: expected a numeric order field"))?;
        let id = comparison_key(id)?;
        check_number(revision)?;
        if let Some(&position) = positions.get(&id) {
            let winner = &mut winners[position];
            match compare_numbers(revision, winner.0) {
                Ordering::Greater => *winner = (revision, row, false),
                Ordering::Equal => winner.2 |= !same_record(winner.1, row),
                Ordering::Less => (),
            }
        } else {
            if winners.len() == GROUPS_MAX {
                return Err(format!("more than {GROUPS_MAX} distinct keys"));
            }
            positions.insert(id, winners.len());
            winners.push((revision, row, false));
        }
    }
    if winners.iter().any(|winner| winner.2) {
        return Err("conflicting rows tied for highest order".into());
    }
    // A subset of the already bounded rows cannot increase their size.
    Ok(Value::Array(winners.into_iter().map(|(_, row, _)| row.clone()).collect()))
}

fn group_rows(value: &Value, op: &Value) -> Result<Value, String> {
    let rows = value.as_array().ok_or("expected a list of rows")?;
    let field = op["field"].as_str().ok_or("invalid group field")?;
    let sum = op.get("sum").and_then(Value::as_str);
    // Borrow the keys and maintain explicit insertion order. No input rows
    // are copied into the groups, regardless of how large each group grows.
    let mut positions = HashMap::new();
    let mut groups: Vec<(&Value, usize, NumericTotal)> = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let fields = row
            .as_object()
            .ok_or_else(|| format!("row {index}: expected an object"))?;
        let key = fields
            .get(field)
            .filter(|key| !key.is_array() && !key.is_object())
            .ok_or_else(|| format!("row {index}: the grouping field must contain a scalar"))?;
        let lookup = comparison_key(key)?;
        let position = match positions.get(&lookup) {
            Some(position) => *position,
            None => {
                if groups.len() == GROUPS_MAX {
                    return Err(format!(
                        "more than {GROUPS_MAX} groups. Narrow the rows before groupBy"
                    ));
                }
                let position = groups.len();
                positions.insert(lookup, position);
                groups.push((key, 0, NumericTotal::default()));
                position
            }
        };
        let (_, count, total) = &mut groups[position];
        *count += 1;
        if let Some(sum) = sum {
            let value = fields
                .get(sum)
                .and_then(Value::as_number)
                .ok_or_else(|| format!("row {index}: the sum field must contain a number"))?;
            total.add(value)?;
        }
    }
    let mut output = Vec::with_capacity(groups.len());
    let mut size = 2;
    for (key, count, total) in groups {
        let mut row = json!({"key":key, "count":count});
        if sum.is_some() {
            row["sum"] = Value::Number(total.finish()?);
        }
        account(&mut size, &row)?;
        output.push(row);
    }
    Ok(Value::Array(output))
}

fn filter(value: &Value, op: &Value) -> Result<Value, String> {
    match op["op"].as_str() {
        Some("lines") => {
            let mut rows = Vec::new();
            let mut size = 2;
            for text in texts(value)? {
                for line in text.split('\n').map(|l| l.trim_end_matches('\r')) {
                    if !line.is_empty() {
                        let row = json!(line);
                        account(&mut size, &row)?;
                        rows.push(row);
                    }
                }
            }
            if rows.is_empty() && op["requireMatch"] == true {
                return Err("no paths matched. Check the glob and project folder".into());
            }
            Ok(Value::Array(rows))
        }
        Some("jsonLines") => {
            let prefix = op["prefix"].as_str().ok_or("missing prefix")?;
            let mut rows = Vec::new();
            let mut size = 2;
            for text in texts(value)? {
                for line in text.split('\n') {
                    if prefix.is_empty() && line.trim().is_empty() {
                        continue;
                    }
                    if let Some(json) = line.strip_prefix(prefix) {
                        let row: Value = serde_json::from_str(json)
                            .map_err(|_| "a line with the prefix is not followed by valid JSON")?;
                        account(&mut size, &row)?;
                        rows.push(row);
                    }
                }
            }
            // A manifest predicate selecting no files is an actual empty
            // population. A file with no recognized records may mean the
            // model guessed the wrong format. Never certify it as zero.
            if rows.is_empty() && op["requireMatch"] == true
                && !value.as_array().is_some_and(Vec::is_empty) {
                return Err("no records matched. Check the literal prefix on a sample line".into());
            }
            // An empty selection has no schema. Otherwise even a sparse
            // field or explicit null establishes that the key exists.
            if !rows.is_empty() {
                for field in op["requireFields"].as_array().into_iter().flatten() {
                    let key = field.as_str().ok_or("invalid field name")?;
                    if !rows.iter().any(|row| row.get(key).is_some()) {
                        return Err(format!(
                            "no input row has field {field}. Check the exact key on a sample row"
                        ));
                    }
                }
            }
            Ok(Value::Array(rows))
        }
        Some("fieldEquals" | "fieldCompare") => {
            let rows = value.as_array().ok_or("expected a list of rows")?;
            let key = op["field"].as_str().ok_or("invalid field")?;
            let expected = comparison_key(&op["value"])?;
            let cmp = if op["op"] == "fieldCompare" {
                Some((
                    op["cmp"].as_str().ok_or("invalid comparison")?,
                    op["value"]
                        .as_number()
                        .ok_or("expected a numeric threshold")?,
                ))
            } else {
                None
            };
            let mut matches = Vec::new();
            let mut size = 2;
            for (index, row) in rows.iter().enumerate() {
                let fields = row
                    .as_object()
                    .ok_or_else(|| format!("row {index}: expected an object"))?;
                let Some(actual) = fields.get(key) else { continue };
                let keep = match cmp {
                    None => comparison_key(actual)? == expected,
                    Some((cmp, threshold)) => {
                        let Some(n) = actual.as_number() else { continue };
                        check_number(n)?;
                        let order = compare_numbers(n, threshold);
                        match cmp {
                            "gt" => order.is_gt(),
                            "gte" => order.is_ge(),
                            "lt" => order.is_lt(),
                            "lte" => order.is_le(),
                            _ => false, // validate_pipe preflights every comparison.
                        }
                    }
                };
                if keep {
                    account(&mut size, row)?;
                    matches.push(row.clone());
                }
            }
            Ok(Value::Array(matches))
        }
        Some("latestBy") => latest_rows(value, op),
        Some("groupBy") => group_rows(value, op),
        Some("pick") => {
            let fields = op["fields"].as_array().ok_or("invalid fields")?;
            let pick = |row: &Value| -> Result<Value, String> {
                let mut selected = Map::new();
                let mut size = 2;
                for key in fields {
                    let value = field(row, key)?;
                    size += key.to_string().len() + 1;
                    account(&mut size, value)?;
                    selected.insert(key.as_str().ok_or("invalid field")?.into(), value.clone());
                }
                Ok(Value::Object(selected))
            };
            if let Value::Array(rows) = value {
                let mut selected = Vec::new();
                let mut size = 2;
                for (index, row) in rows.iter().enumerate() {
                    let row = pick(row).map_err(|why| format!("row {index}: {why}"))?;
                    account(&mut size, &row)?;
                    selected.push(row);
                }
                Ok(Value::Array(selected))
            } else {
                pick(value)
            }
        }
        Some("stats" | "sum") => {
            let rows = value
                .as_array()
                .ok_or_else(|| format!("got {}; expected a list", kind(value)))?;
            let stats = op["op"] == "stats";
            if stats && op.get("field").is_none() {
                return Ok(json!({"count":rows.len()}));
            }
            let mut total = NumericTotal::default();
            for (index, row) in rows.iter().enumerate() {
                let number = match op.get("field") {
                    // The usual slip: $collect of per-call rows is a list of
                    // lists, which has no fields to add up.
                    Some(key) if row.is_array() => {
                        return Err(format!(
                            "item {index} is a list, not a row with field {key}; sum each list first, or use jsonLines on a forEach result for one flat list"
                        ));
                    }
                    Some(key) => field(row, key).map_err(|why| format!("row {index}: {why}"))?,
                    None => row,
                };
                let number = number.as_number()
                    .ok_or_else(|| format!("item {index} is {}; expected a number", kind(number)))?;
                total.add(number)?;
            }
            let sum = Value::Number(total.finish()?);
            if stats {
                Ok(json!({"count":rows.len(),"total":sum}))
            } else {
                Ok(sum)
            }
        }
        Some("length") => match value {
            Value::Array(rows) => Ok(json!(rows.len())),
            // The prototype counts JS UTF-16 code units, not UTF-8 bytes.
            Value::String(text) => Ok(json!(text.encode_utf16().count())),
            other => Err(format!("got {}; expected text or a list", kind(other))),
        },
        _ => Err("unknown filter".into()),
    }
}

#[cfg(test)]
mod field_equals_tests {
    use super::*;

    #[test]
    fn filter_fields_only_require_presence_when_requested() {
        let text = json!(r#"{"id":1,"rev":1,"flag":null}
{"id":1,"rev":2}"#);
        let parse = json!({"op":"jsonLines","prefix":"","requireFields":["flag"]});
        let latest = json!({"op":"latestBy","field":"id","order":"rev"});
        let is_null = json!({"op":"fieldEquals","field":"flag","value":null});
        let stats = json!({"op":"stats","field":"id"});
        for (ops, expected) in [
            (json!([parse, is_null, stats]), json!({"count":1,"total":1})),
            (json!([parse, latest, is_null, stats]), json!({"count":0,"total":0})),
            (json!([{"op":"jsonLines","prefix":""},
                    {"op":"fieldEquals","field":"unknown","value":true}, stats]),
             json!({"count":0,"total":0})),
        ] {
            validate_pipe(Some(&ops)).unwrap();
            assert_eq!(pipe(&text, Some(&ops)).unwrap(), expected);
        }
        for keys in [json!("x"), json!([null]), json!([""]), json!(vec!["x"; 9])] {
            let ops = json!([{"op":"jsonLines","prefix":"","requireFields":keys}]);
            assert!(validate_pipe(Some(&ops)).is_err());
        }
    }

    #[test]
    fn conditional_count_and_sum_preserve_types_and_skip_missing_fields() {
        let rows = json!([{"x":"1","n":5},{"x":1,"n":11},{"n":17},{"x":null,"n":3}]);
        for (value, count, sum) in [
            (json!("1"), 1, 5.0),
            (json!(null), 1, 3.0),
            (json!("unknown"), 0, 0.0),
        ] {
            let op = json!({"op":"fieldEquals","field":"x","value":value});
            validate_pipe(Some(&json!([op]))).unwrap();
            let selected = filter(&rows, &op).unwrap();
            assert_eq!(filter(&selected, &json!({"op":"length"})).unwrap(), count);
            assert_eq!(
                filter(&selected, &json!({"op":"sum","field":"n"})).unwrap(),
                sum
            );
        }
        assert!(validate_pipe(Some(&json!([{"op":"fieldEquals","field":"x"}]))).is_err());
    }
}

#[cfg(test)]
mod aggregation_tests {
    use super::*;

    #[test]
    fn numeric_keys_match_across_json_spellings_without_coercing_other_types() {
        let rows: Value = serde_json::from_str(
            r#"[{"k":1},{"k":1.0},{"k":1e0},{"k":"1"},{"k":true},{"k":1.5},
                {"k":0},{"k":-0.0},{"k":9007199254740992},{"k":9007199254740993}]"#,
        ).unwrap();
        for (value, count) in [
            (json!(1), 3),
            (json!(1.0), 3),
            (json!(-0.0), 2),
            (json!("1"), 1),
            (json!(true), 1),
            (json!(1.5), 1),
            (json!(9007199254740993u64), 1),
        ] {
            let op = json!({"op":"fieldEquals","field":"k","value":value});
            assert_eq!(filter(&rows, &op).unwrap().as_array().unwrap().len(), count);
        }
        let group = json!({"op":"groupBy","field":"k"});
        assert_eq!(filter(&rows, &group).unwrap(), json!([
            {"key":1,"count":3},{"key":"1","count":1},{"key":true,"count":1},
            {"key":1.5,"count":1},{"key":0,"count":2},
            {"key":9007199254740992u64,"count":1},{"key":9007199254740993u64,"count":1}
        ]));
    }

    #[test]
    fn latest_numeric_keys_reconcile_equivalent_retries_but_keep_real_conflicts() {
        let op = json!({"op":"latestBy","field":"key","order":"rev"});
        let mut rows = json!([
            {"key":1,"rev":1,"amount":3},
            {"key":1.0,"rev":2,"amount":4,"info":[{"v":0}]},
            {"key":1,"rev":2.0,"amount":4.0,"info":[{"v":-0.0}]},
            {"key":"1","rev":3,"amount":7}
        ]);
        assert_eq!(filter(&rows, &op).unwrap(), json!([rows[1],rows[3]]));
        for conflict in [json!(1), json!("0"), json!(false), json!([])] {
            rows[2]["info"][0]["v"] = conflict;
            assert!(filter(&rows, &op).unwrap_err().contains("conflicting"));
        }
    }

    #[test]
    fn decimal_alignment_is_checked_and_cancellation_releases_the_scale() {
        let sum = |rows: Value| filter(&rows, &json!({"op":"sum"}));
        assert_eq!(sum(json!([1e-100, -1e-100, 2])).unwrap(), 2);
        assert_eq!(sum(json!([2, -2, 1e-100])).unwrap(), json!(1e-100));
        assert_eq!(sum(json!([0.03, -0.25, -0.1])).unwrap(), json!(-0.32));
        for rows in [json!([1, 1e-100]), json!([1e-100, 1]), json!([u64::MAX, 1e-20])] {
            assert!(sum(rows).unwrap_err().contains("precision"));
        }
    }

    #[test]
    fn summing_qualifying_groups_preserves_large_integers() {
        let rows = json!([{"k":"a","n":9_007_199_254_740_993_u64},{"k":"b","n":4}]);
        let ops = json!([
            {"op":"groupBy","field":"k","sum":"n"},
            {"op":"fieldCompare","field":"sum","cmp":"gt","value":100},
            {"op":"sum","field":"sum"}
        ]);
        assert_eq!(pipe(&rows, Some(&ops)).unwrap(), json!(9_007_199_254_740_993_u64));
    }

    #[test]
    fn field_compare_preserves_integer_precision_and_never_coerces_text() {
        let edge = 9_007_199_254_740_992_u64;
        let rows = json!([
            {"x": edge + 1}, {"x": edge}, {"x": -2}, {"x": -2.5}, {"x": u64::MAX},
            {"x": "9007199254740993"}, {"x": null}, {}
        ]);
        for (cmp, threshold, expected) in [
            (
                "gt",
                json!(edge),
                json!([{"x":edge + 1},{"x":u64::MAX}]),
            ),
            (
                "gt",
                json!((edge - 1) as f64),
                json!([{"x":edge + 1},{"x":edge},{"x":u64::MAX}]),
            ),
            (
                "gte",
                json!(edge + 1),
                json!([{"x":edge + 1},{"x":u64::MAX}]),
            ),
            ("lt", json!(-2), json!([{"x":-2.5}])),
            ("lte", json!(-2.0), json!([{"x":-2},{"x":-2.5}])),
            ("gt", json!(u64::MAX), json!([])),
        ] {
            let op = json!({"op":"fieldCompare","cmp":cmp,"field":"x","value":threshold});
            validate_pipe(Some(&json!([op]))).unwrap();
            assert_eq!(filter(&rows, &op).unwrap(), expected);
        }
        let ambiguous = json!({"op":"fieldCompare","cmp":"gt","field":"x","value":edge as f64});
        assert!(filter(&rows, &ambiguous).is_err());
        let op = json!({"op":"fieldCompare","cmp":"gt","field":"x","value":edge});
        assert!(filter(&json!([{}, "PRIVATE"]), &op)
            .unwrap_err()
            .contains("row 1"));
        let order =
            |a: Value, b: Value| compare_numbers(a.as_number().unwrap(), b.as_number().unwrap());
        assert_eq!(order(json!(edge + 1), json!(edge as f64)), Ordering::Greater);
        assert_eq!(
            order(json!(i64::MIN), json!(-2f64.powi(63))),
            Ordering::Equal
        );
        assert_eq!(order(json!(i64::MAX), json!(2f64.powi(63))), Ordering::Less);
        assert_eq!(order(json!(u64::MAX), json!(2f64.powi(64))), Ordering::Less);
        assert_eq!(
            order(json!(-2f64.powi(64)), json!(i64::MIN)),
            Ordering::Less
        );
        assert_eq!(
            order(json!(-1), json!(-1.0000000000000002)),
            Ordering::Greater
        );
        assert_eq!(order(json!(-0.0000000000000002), json!(0)), Ordering::Less);
    }

    #[test]
    fn grouped_counts_and_sums_preserve_keys_order_and_large_integer_totals() {
        let rows = json!([
            {"k":"1","n":u64::MAX}, {"k":1,"n":0.75}, {"k":null,"n":-1},
            {"k":"1","n":-2}, {"k":1,"n":0.125}, {"k":false,"n":0}
        ]);
        let op = json!({"op":"groupBy","field":"k","sum":"n"});
        assert_eq!(
            filter(&rows, &op).unwrap(),
            json!([
                {"key":"1","count":2,"sum":u64::MAX - 2},
                {"key":1,"count":2,"sum":0.875},
                {"key":null,"count":1,"sum":-1},
                {"key":false,"count":1,"sum":0}
            ])
        );
        let counts = json!({"op":"groupBy","field":"k"});
        assert_eq!(
            filter(&json!([{"k":"A"},{"k":"A"}]), &counts).unwrap(),
            json!([{"key":"A","count":2}])
        );
        assert_eq!(filter(&json!([]), &op).unwrap(), json!([]));
    }

    #[test]
    fn group_limits_and_invalid_data_fail_without_disclosing_values() {
        let op = json!({"op":"groupBy","field":"k","sum":"n"});
        let mut rows: Vec<_> = (0..GROUPS_MAX).map(|i| json!({"k":i,"n":1})).collect();
        assert_eq!(
            filter(&Value::Array(rows.clone()), &op)
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            GROUPS_MAX
        );
        rows.push(json!({"k":GROUPS_MAX,"n":1}));
        assert!(filter(&Value::Array(rows), &op)
            .unwrap_err()
            .contains("128 groups"));
        for invalid in [
            json!([{"k":"PRIVATE","n":"PRIVATE"}]),
            json!([{"k":"PRIVATE"}]),
            json!([{"n":1}]),
            json!([{"k":["PRIVATE"],"n":1}]),
            json!([{"k":"PRIVATE","n":u64::MAX},{"k":"PRIVATE","n":1}]),
            json!([{"k":"PRIVATE","n":1e308},{"k":"PRIVATE","n":1e308}]),
        ] {
            assert!(!filter(&invalid, &op).unwrap_err().contains("PRIVATE"));
        }
        let huge = json!([{"k":"x".repeat(VALUE_MAX),"n":1}]);
        assert!(filter(&huge, &op).unwrap_err().contains("1MiB"));
    }

    #[test]
    fn new_filters_are_preflighted_and_unavailable_inputs_never_return_totals() {
        let write =
            json!([[{"id":"w","tool":"write_file","args":{"path":"out","content":"data"}}]]);
        for op in [
            json!({"op":"fieldCompare","field":"n","cmp":"ne","value":1}),
            json!({"op":"fieldCompare","field":"n","cmp":"lt","value":"1"}),
            json!({"op":"fieldCompare","field":"","cmp":"lt","value":1}),
            json!({"op":"groupBy","field":"k","sum":null}),
            json!({"op":"groupBy","field":"k","sumField":"n"}),
        ] {
            let invalid = json!({"stages":write,"output":{"$ref":"w","pipe":[op]}});
            assert!(validate(&invalid).is_err());
        }
        let results = Results::from([("denied".to_string(), Err(REFUSED))]);
        let mut lost = Vec::new();
        let output = json!({"safe":1,"totals":{"$collect":[{"k":"a","n":1},{"$ref":"denied"}],
                    "pipe":[{"op":"groupBy","field":"k","sum":"n"}]}});
        assert_eq!(
            resolve_output(&output, &results, &mut lost).unwrap(),
            json!({"safe":1,"totals":null})
        );
        assert_eq!(lost.len(), 1);
        assert!(lost[0].1.contains(REFUSED));
    }

    #[test]
    fn reference_diagnostics_locate_the_consumer_and_producer() {
        let consumer = json!({"id":"f","tool":"read_file","forEach":{"$ref":"d","pipe":[{"op":"lines"}]},
                              "args":{"path":{"$item":true}}});
        let producer = json!({"id":"d","tool":"read_file","args":{"path":"dispatch.txt"}});
        let invalid = json!({"stages":[[consumer,producer]],"output":{"$ref":"f"}});
        let why = validate(&invalid).err().unwrap();
        assert!(why.contains("stages[0] call \"f\" forEach") && why.contains("$ref \"d\""));
        assert!(why.contains("earlier stage"));
        let corrected = json!({"stages":[[producer],[consumer]],"output":{"$ref":"f"}});
        assert!(validate(&corrected).is_ok());
        let unknown = json!({"stages":[[producer]],"output":{"$ref":"typo"}});
        let why = validate(&unknown).err().unwrap();
        assert!(why.contains("output") && why.contains("\"typo\" names no call"));
        let malformed = json!({"stages":[[producer]],"output":{"$ref":"UNTRUSTED\n".repeat(100)}});
        assert!(!validate(&malformed).err().unwrap().contains("UNTRUSTED"));
    }
}
