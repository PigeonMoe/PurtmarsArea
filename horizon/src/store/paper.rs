use indexmap::IndexMap;
use serde::de::{Deserialize, Deserializer, Error, MapAccess, Visitor};
use serde_yaml_ng::{Mapping, Number, Value};
use std::{borrow::Cow, fmt, marker::PhantomData};
use uuid::Uuid;

// AreaStore.number requires Number.doubleValue() == Number.intValue().
// Unlike Bukkit's getInt used by legacy imports, it must never truncate.
pub(super) fn coordinate<'de, D: Deserializer<'de>>(input: D) -> Result<i32, D::Error> {
    Number::deserialize(input)?
        .as_f64()
        .filter(|n| *n == f64::from(*n as i32))
        .map(|n| n as i32)
        .ok_or_else(|| D::Error::custom("领地坐标必须为 32 位整数"))
}

// IndexMap normally replaces an earlier record before AreaIndex::add can
// see the duplicate. Check the parsed UUID, including mixed-case spellings.
pub(super) fn unique_areas<'de, D: Deserializer<'de>, V: Deserialize<'de>>(
    input: D,
) -> Result<IndexMap<Uuid, V>, D::Error> {
    struct Areas<V>(PhantomData<V>);
    impl<'de, V: Deserialize<'de>> Visitor<'de> for Areas<V> {
        type Value = IndexMap<Uuid, V>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("以唯一 UUID 为键的领地记录")
        }

        fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
            let mut areas = IndexMap::new();
            while let Some(id) = map.next_key::<Uuid>()? {
                if areas.contains_key(&id) {
                    return Err(M::Error::custom(format!("重复领地 ID：{id}")));
                }
                areas.insert(id, map.next_value()?);
            }
            Ok(areas)
        }
    }
    input.deserialize_map(Areas(PhantomData))
}

pub(super) fn document(text: &str) -> Result<Cow<'_, str>, String> {
    if !text.contains("<<") {
        return Ok(Cow::Borrowed(text));
    }
    let mut root: Value = super::decode(text)?;
    // Value loses scalar style. In a second parse, a plain << becomes a
    // number, while quoted, escaped or !!str keys remain strings. Only use
    // that parse for key types, never for the data or permissions we load.
    let styles: Value = super::decode(&text.replace("<<", "0x3c3c3c3c3c3c3c3c"))?;
    let mut changed = false;
    expand(&mut root, &styles, &mut changed)?;
    if !changed {
        return Ok(Cow::Borrowed(text));
    }
    // from_value rejects numeric keys and core IDs for String fields. Keep
    // the typed YAML reader, which accepts scalar text and respects quotes.
    serde_yaml_ng::to_string(&root)
        .map(Cow::Owned)
        .map_err(|err| err.to_string())
}

fn expand(node: &mut Value, styles: &Value, changed: &mut bool) -> Result<(), String> {
    const INVALID: &str = "无法确认 YAML 合并键的类型";
    match node {
        Value::Mapping(map) => {
            let keys = styles
                .as_mapping()
                .filter(|m| m.len() == map.len())
                .ok_or(INVALID)?;
            let mut merge = false;
            // Resolve sources before applying first-source precedence. Insert
            // at the merge key's position to preserve Paper's iteration order.
            for ((key, value), (style, child)) in map.iter_mut().zip(keys) {
                if key == "<<" && style.as_u64() == Some(0x3c3c3c3c3c3c3c3c) {
                    merge = true;
                }
                expand(value, child, changed)?;
            }
            if merge {
                *changed = true;
                for (key, value) in std::mem::take(map) {
                    if key != "<<" {
                        map.insert(key, value);
                    } else if let Value::Sequence(sources) = value {
                        for source in sources {
                            inherit(map, source)?;
                        }
                    } else {
                        inherit(map, value)?;
                    }
                }
            }
        }
        Value::Sequence(items) => {
            let children = styles
                .as_sequence()
                .filter(|s| s.len() == items.len())
                .ok_or(INVALID)?;
            for (item, child) in items.iter_mut().zip(children) {
                expand(item, child, changed)?;
            }
        }
        Value::Tagged(tagged) => expand(&mut tagged.value, styles, changed)?,
        _ => {}
    }
    Ok(())
}

fn inherit(target: &mut Mapping, source: Value) -> Result<(), String> {
    let Value::Mapping(defaults) = source else {
        return Err("YAML 合并键 << 需要映射或映射列表".into());
    };
    for (key, value) in defaults {
        target.entry(key).or_insert(value);
    }
    Ok(())
}
