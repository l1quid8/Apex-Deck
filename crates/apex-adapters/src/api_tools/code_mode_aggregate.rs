//! Lower short, read-only summaries to normal Code Mode calls. This module
//! never opens a file or interprets any values read from the filesystem.
use serde_json::{json, Value};
use std::borrow::Cow;

fn only(value: &Value, name: &str, keys: &[&str]) -> Result<(), String> {
    if !value
        .as_object()
        .is_some_and(|m| m.keys().all(|k| keys.contains(&k.as_str())))
    {
        return Err(format!(
            "{name} must be an object with only these keys: {}",
            keys.join(", ")
        ));
    }
    Ok(())
}

fn name<'a>(obj: &'a Value, key: &str) -> Result<&'a str, String> {
    obj[key]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| format!("{key} must be a nonempty string"))
}

fn rows(spec: &Value, query: &str, trailing_filters: usize) -> Result<Vec<Value>, String> {
    let prefix = spec["prefix"]
        .as_str()
        .ok_or("supply a literal prefix, or an empty string for JSONL")?;
    let mut pipe = vec![json!({"op":"jsonLines","prefix":prefix,"requireMatch":true})];
    if let Some(latest) = spec.get("latestBy") {
        only(latest, "latestBy", &["field", "order"])?;
        pipe.push(
            json!({"op":"latestBy","field":name(latest,"field")?,"order":name(latest,"order")?}),
        );
    }
    if let Some(conditions) = spec.get("where") {
        let fields = conditions
            .as_object()
            .ok_or("where must map field names to exact scalar values")?;
        // Each predicate lowers to a filter. Give the caller the actual
        // budget for this query before expanding a potentially long list.
        let limit = super::expressions::PIPE_MAX - pipe.len() - trailing_filters;
        if fields.len() > limit {
            return Err(format!(
                "{query}.where supports at most {limit} fields in this query, got {}",
                fields.len()
            ));
        }
        // Check every key against the original records, before latestBy
        // or a different condition can discard its only occurrence.
        pipe[0]["requireFields"] = json!(fields.keys().collect::<Vec<_>>());
        for (key, value) in fields {
            if key.is_empty() || value.is_array() || value.is_object() {
                return Err("where must map field names to exact scalar values".into());
            }
            pipe.push(json!({"op":"fieldEquals","field":key,"value":value}));
        }
    }
    Ok(pipe)
}

fn expand(spec: &Value) -> Result<Value, String> {
    only(
        spec,
        "aggregate",
        &[
            "glob", "files", "manifest", "prefix", "latestBy", "where", "sum", "groupBy", "having",
        ],
    )?;
    let mut stages = Vec::new();
    let mut path = json!({"$item":true});
    let files = match (spec.get("glob"), spec.get("files"), spec.get("manifest")) {
        (Some(_), None, None) => {
            let pattern = name(spec, "glob")?;
            if pattern.trim() != pattern {
                return Err("glob must not have surrounding whitespace".into());
            }
            stages.push(json!([{"id":"source","tool":"glob","args":{"pattern":pattern}}]));
            json!({"$ref":"source","pipe":[{"op":"lines","requireMatch":true}]})
        }
        (None, Some(Value::Array(files)), None) => {
            if files.is_empty()
                || files
                    .iter()
                    .any(|f| f.as_str().is_none_or(|s| s.trim().is_empty()))
            {
                return Err("files must be a nonempty list of path strings".into());
            }
            Value::Array(files.clone())
        }
        (None, None, Some(index)) => {
            only(index, "manifest", &["path", "prefix", "where", "field"])?;
            let index_path = name(index, "path")?;
            if index_path.trim() != index_path {
                return Err("manifest path must not have surrounding whitespace".into());
            }
            stages.push(json!([{"id":"source","tool":"read_file","args":{"path":index_path}}]));
            // Project a field from the matched row as data at execution time.
            // The normal path resolution and permission check run per child.
            path["path"] = json!([name(index, "field")?]);
            json!({"$ref":"source","pipe":rows(index, "manifest", 0)?})
        }
        _ => {
            return Err(
                "aggregate needs exactly one source: glob pattern, files array or manifest object"
                    .into(),
            )
        }
    };
    stages.push(json!([{"id":"data","tool":"read_file","forEach":files,"args":{"path":path}}]));

    // Reserve stats or groupBy. A having query needs groupBy, comparison and stats.
    let trailing_filters = match (spec.get("having"), spec.get("groupBy")) {
        (Some(_), None) => return Err("having applies to group sums and requires groupBy".into()),
        (Some(_), Some(_)) => 3,
        (None, _) => 1,
    };
    let mut pipe = rows(spec, "aggregate", trailing_filters)?;
    let mut stats = json!({"op":"stats"});
    if let Some(group) = spec.get("groupBy") {
        let mut by = json!({"op":"groupBy","field":group});
        if spec.get("sum").is_some() {
            by["sum"] = json!(name(spec, "sum")?);
        }
        pipe.push(by);
        if let Some(having) = spec.get("having") {
            let (cmp, threshold) = having
                .as_object()
                .filter(|m| m.len() == 1)
                .and_then(|m| m.iter().next())
                .filter(|_| spec.get("sum").is_some())
                .ok_or("having requires a sum field and one threshold, e.g. {\"gt\":5}")?;
            if !matches!(cmp.as_str(), "gt" | "gte" | "lt" | "lte") || !threshold.is_number() {
                return Err("having needs one numeric group sum test, e.g. {\"gt\":5}. Use gt, gte, lt or lte".into());
            }
            pipe.push(json!({"op":"fieldCompare","field":"sum","cmp":cmp,"value":threshold}));
            stats["field"] = json!("sum");
            pipe.push(stats);
        }
    } else {
        if spec.get("sum").is_some() {
            stats["field"] = json!(name(spec, "sum")?);
        }
        pipe.push(stats);
    }
    Ok(json!({"stages":stages,"output":{"$ref":"data","pipe":pipe}}))
}

/// Accept the existing single arguments wrapper. Never let a second form,
/// even inside a wrapper, silently change the kind of operation approved.
pub(super) fn normalize(input: &Value) -> Result<Cow<'_, Value>, String> {
    let mut value = input;
    if let Some(args) = input.get("arguments") {
        only(input, "wrapper", &["arguments"])?;
        value = args;
    }
    if let Some(spec) = value.get("aggregate") {
        only(value, "aggregate request", &["aggregate"])?;
        super::expressions::check_size(input)?;
        return expand(spec).map(Cow::Owned);
    }
    Ok(Cow::Borrowed(value))
}
