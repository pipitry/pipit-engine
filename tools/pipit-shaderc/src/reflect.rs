//! Validate the *emitted* SPIR-V, not source annotations or unused globals.
use crate::{Result, mode};
use pipit_pshd::{Binding, Kind, Layout, Stage};
use serde_json::{Value, json};

fn number(value: &Value) -> Result<u32> {
    Ok(value
        .as_u64()
        .ok_or("missing reflection integer")?
        .try_into()?)
}

fn members<'a>(types: &'a Value, ty: &Value) -> Result<&'a [Value]> {
    let name = ty.as_str().ok_or("missing buffer type")?;
    Ok(types[name]["members"]
        .as_array()
        .ok_or("missing block members")?)
}

fn width(ty: &Value) -> Option<u32> {
    match ty.as_str()? {
        "uint" | "int" | "float" => Some(4),
        "vec4" | "uvec4" | "ivec4" => Some(16),
        _ => None,
    }
}

// Only flat records of one lane width are portable. Never infer padding
// from the next offset, the declared block size or the outer array stride.
fn record(types: &Value, ty: &Value) -> Result<u32> {
    let fields = members(types, ty)?;
    let lane =
        width(&fields.first().ok_or("empty record")?["type"]).ok_or("unsupported record field")?;
    let mut bytes = 0u32;
    for field in fields {
        if width(&field["type"]) != Some(lane)
            || field.get("array").is_some()
            || field["offset"] != bytes
        {
            return Err("expected dense fields of one width".into());
        }
        bytes = bytes.checked_add(lane).ok_or("record too large")?;
    }
    Ok(bytes)
}

fn resource(types: &Value, group: &str, item: &Value) -> Result<(Kind, u32)> {
    let ty = &item["type"];
    if item.get("array").is_some() {
        return Err("descriptor arrays are not supported".into());
    }
    Ok(match group {
        "textures" if ty == "sampler2D" => (Kind::Sampler, 0),
        "separate_images" if ty == "texture2D" => (Kind::ReadTexture, 0),
        "images" if ty == "image2D" && item["readonly"] != true => (Kind::WriteTexture, 0),
        "ubos" => {
            let bytes = record(types, ty)?;
            if !bytes.is_multiple_of(16) || item["block_size"] != bytes {
                return Err("uniform block size mismatch".into());
            }
            (Kind::Uniform, bytes)
        }
        "ssbos" => {
            let [array] = members(types, ty)? else {
                return Err("expected a structured storage buffer".into());
            };
            let element = &array["type"];
            let stride = match width(element) {
                Some(bytes) => bytes,
                None => record(types, element)?,
            };
            if item["block_size"] != 0
                || array["offset"] != 0
                || array["array"] != json!([0])
                || array
                    .get("array_size_is_literal")
                    .is_some_and(|v| *v != json!([true]))
                || array["array_stride"] != stride
            {
                return Err("storage buffer layout mismatch".into());
            }
            let kind = if item["readonly"] == true {
                Kind::ReadBuffer
            } else {
                Kind::WriteBuffer
            };
            (kind, stride)
        }
        _ => return Err(format!("unsupported resource: {group} {ty}").into()),
    })
}

pub fn layout(bytes: &[u8], stage: Stage, entry: &str) -> Result<Layout> {
    let doc: Value = serde_json::from_slice(bytes)?;
    let [point] = doc["entryPoints"]
        .as_array()
        .ok_or("missing entry points")?
        .as_slice()
    else {
        return Err("expected exactly one entry point".into());
    };
    if point["name"] != entry || point["mode"] != mode(stage) {
        return Err("reflected entry or shader stage mismatch".into());
    }
    let workgroup = if stage == Stage::Compute {
        if point["workgroup_size_is_spec_constant_id"] != json!([false, false, false]) {
            return Err("expected a literal workgroup size".into());
        }
        serde_json::from_value(point["workgroup_size"].clone())?
    } else {
        [0; 3]
    };

    let mut resources = Vec::new();
    for (group, items) in doc.as_object().ok_or("invalid reflection")? {
        if matches!(
            group.as_str(),
            "entryPoints" | "inputs" | "outputs" | "types"
        ) {
            continue;
        }
        for item in items.as_array().ok_or("unrecognized reflection field")? {
            let (kind, bytes) = resource(&doc["types"], group, item)?;
            resources.push((
                kind,
                number(&item["set"])?,
                number(&item["binding"])?,
                bytes,
            ));
        }
    }
    resources.sort_unstable();
    let mut bindings = Vec::new();
    for chunk in resources.chunk_by(|a, b| a.0 == b.0) {
        for (slot, &(kind, _, _, bytes)) in chunk.iter().enumerate() {
            bindings.push(Binding {
                kind,
                slot: slot.try_into()?,
                bytes,
            });
        }
    }
    let layout = Layout::new(stage, workgroup, bindings)?;
    for ((kind, set, binding, _), expected) in resources.into_iter().zip(layout.locations()) {
        if (set, binding) != (expected.set, expected.binding) {
            return Err(format!(
                "{kind:?}: set {set} binding {binding}, expected set {} binding {}",
                expected.set, expected.binding
            )
            .into());
        }
    }
    Ok(layout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_wrong_sets_gaps_duplicates_and_unsupported_resources() {
        let texture = json!({"type":"sampler2D", "set":2, "binding":0});
        let doc = json!({
            "entryPoints":[{"name":"shade", "mode":"frag"}],
            "textures":[texture],
        });
        let parse = |v: &Value| layout(v.to_string().as_bytes(), Stage::Fragment, "shade");
        assert_eq!(parse(&doc).unwrap().count(Kind::Sampler), 1);
        for (path, bad) in [
            ("/textures/0/set", json!(0)),
            ("/textures/0/binding", json!(1)),
            ("/textures", json!([texture, texture])),
            ("/entryPoints/0/mode", json!("vert")),
            ("/textures/0/type", json!("samplerCube")),
        ] {
            let mut invalid = doc.clone();
            *invalid.pointer_mut(path).unwrap() = bad;
            assert!(parse(&invalid).is_err(), "{path}");
        }
        let mut extra = doc;
        extra["push_constants"] = json!([{"type":"_1"}]);
        assert!(parse(&extra).is_err());
    }

    #[test]
    fn matching_block_size_is_not_sufficient() {
        let item = json!({"type":"block", "block_size":16});
        let mut types = json!({"block":{"members":[{"type":"vec4", "offset":0}]}});
        assert_eq!(
            resource(&types, "ubos", &item).unwrap(),
            (Kind::Uniform, 16)
        );
        for fields in [
            json!([]),
            json!([{"type":"vec3", "offset":0}]),
            json!([{"type":"mat3", "offset":0}]),
            json!([{"type":"vec4", "offset":0, "array":[1]}]),
            json!([{"type":"float","offset":0},{"type":"vec4","offset":16}]),
        ] {
            types["block"]["members"] = fields;
            assert!(resource(&types, "ubos", &item).is_err());
        }
        let short = json!({"type":"block", "block_size":4});
        types["block"]["members"] = json!([{"type":"int","offset":0}]);
        assert!(resource(&types, "ubos", &short).is_err());
    }

    #[test]
    fn runtime_array_checks_every_field_and_exact_stride() {
        let item = json!({"type":"block", "block_size":0});
        let mut types = json!({
            "block":{"members":[{"type":"pair","array":[0],"array_size_is_literal":[true],"array_stride":8,"offset":0}]},
            "pair":{"members":[{"type":"int","offset":0},{"type":"float","offset":4}]}
        });
        let check = |types: &Value| resource(types, "ssbos", &item);
        assert_eq!(check(&types).unwrap(), (Kind::WriteBuffer, 8));
        for (path, value) in [
            ("/pair/members/1/offset", json!(8)),
            ("/pair/members/1/type", json!("ivec4")),
            ("/block/members/0/offset", json!(4)),
            ("/block/members/0/array_stride", json!(16)),
            ("/block/members/0/array", json!([0, 1])),
            ("/block/members/0/array_size_is_literal", json!([false])),
        ] {
            let mut bad = types.clone();
            *bad.pointer_mut(path).unwrap() = value;
            assert!(check(&bad).is_err());
        }
        for (size, names) in [
            (4, ["int", "float", "uint"]),
            (16, ["ivec4", "vec4", "uvec4"]),
        ] {
            for name in names {
                let array = &mut types["block"]["members"][0];
                array["type"] = json!(name);
                array["array_stride"] = json!(size);
                assert_eq!(check(&types).unwrap(), (Kind::WriteBuffer, size));
            }
        }
    }
}
