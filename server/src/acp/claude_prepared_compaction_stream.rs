//! Streaming single-pass transcript planning, buffered copy writing, and copy validation for
//! Claude Quick Compact (`claude_prepared_compaction.rs`).
//!
//! CDXC:AgentProviders 2026-12-29 WHY:
//! Reading a multi-GiB transcript (full of base64 screenshots) into one `String`, parsing it into
//! `Vec<Value>` twice, materializing another multi-GiB copy `String`, and parsing the copy again
//! spiked memory by several GiB and wrote pre-compaction history that Claude Code ignores on
//! `--resume`. Here we extract only tiny [`RowMeta`] fields while skipping large payloads with
//! `IgnoredAny`, stream qualifying rows straight to a `BufWriter`, and — when Claude's in-place
//! plugin is loaded so the copy is only used to generate a summary and then deleted — copy only
//! from the active branch's newest `compact_boundary` row (never for older Claude Codes that adopt
//! the copy as the chat's transcript on restart).

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, BufRead as _, BufReader, BufWriter, Seek as _, SeekFrom, Write as _};
use std::path::Path;

use serde::de::{self, Deserialize, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::{json, Value};

use super::claude_in_place_compaction::{summary_text_from_after_cut, SUMMARY_LEAD};
use super::claude_prepared_compaction::{
    is_chain_entry, is_copy_title, is_untouched_after, str_field, uuid_of, CHAIN_TYPES, COPY_TITLE,
    LOST_TASK,
};

/// How much of the source transcript a prepared copy should include.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CopyScope {
    /// Every conversation row from the start of the file up to the cut. Required when an older
    /// Claude Code may adopt the copy as the chat's transcript on restart.
    Full,
    /// Start at the active branch's newest `compact_boundary` row when one precedes the cut and
    /// every active-chain parent stays inside the slice. Valid only when the copy is used solely
    /// to generate an in-place summary and then deleted.
    FromLastCompaction,
}

/// What a single streaming pass over the source transcript discovered for writing the copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CopyPlan {
    pub(crate) cut: String,
    pub(crate) source_session_id: String,
    pub(crate) start_offset: u64,
    pub(crate) start_entry_index: usize,
    pub(crate) cut_entry_index: usize,
    /// True when rows before the active branch's last `compact_boundary` are omitted. A shortened
    /// copy must never be adopted as the chat's transcript by `apply_before_send`.
    pub(crate) shortened: bool,
    /// Upper-bound byte size of the copy that [`write_copy_from_plan`] will write.
    pub(crate) estimated_copy_bytes: u64,
    /// For each entry index in `start_entry_index..=cut_entry_index`, whether it is a chain entry.
    chain_mask: Vec<bool>,
    /// `original_uuid -> kept_copy_uuid` for `copyOf` rows inside the copied slice, used when
    /// `shortened` is true to reparent repeated tool results onto their kept call copy.
    copy_of_remap: HashMap<String, String>,
}

/// Expands fallback `serde::de::Visitor` methods for JSON types that produce a default value while
/// cleanly draining nested arrays and objects with `IgnoredAny`.
macro_rules! fallback_json_visitors {
    ($val:expr; $($skip:ident),*) => {
        fallback_json_visitors!(@emit $val; [unit, none, bool, i64, u64, f64, str, seq, map]; [$($skip),*]);
    };
    (@emit $val:expr; []; [$($skip:ident),*]) => {};
    (@emit $val:expr; [unit $(, $rest:ident)*]; [$($skip:ident),*]) => {
        fallback_json_visitors!(@if_not unit in [$($skip),*] {
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> { Ok($val) }
        });
        fallback_json_visitors!(@emit $val; [$($rest),*]; [$($skip),*]);
    };
    (@emit $val:expr; [none $(, $rest:ident)*]; [$($skip:ident),*]) => {
        fallback_json_visitors!(@if_not none in [$($skip),*] {
            fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> { Ok($val) }
        });
        fallback_json_visitors!(@emit $val; [$($rest),*]; [$($skip),*]);
    };
    (@emit $val:expr; [bool $(, $rest:ident)*]; [$($skip:ident),*]) => {
        fallback_json_visitors!(@if_not bool in [$($skip),*] {
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> { Ok($val) }
        });
        fallback_json_visitors!(@emit $val; [$($rest),*]; [$($skip),*]);
    };
    (@emit $val:expr; [i64 $(, $rest:ident)*]; [$($skip:ident),*]) => {
        fallback_json_visitors!(@if_not i64 in [$($skip),*] {
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> { Ok($val) }
        });
        fallback_json_visitors!(@emit $val; [$($rest),*]; [$($skip),*]);
    };
    (@emit $val:expr; [u64 $(, $rest:ident)*]; [$($skip:ident),*]) => {
        fallback_json_visitors!(@if_not u64 in [$($skip),*] {
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> { Ok($val) }
        });
        fallback_json_visitors!(@emit $val; [$($rest),*]; [$($skip),*]);
    };
    (@emit $val:expr; [f64 $(, $rest:ident)*]; [$($skip:ident),*]) => {
        fallback_json_visitors!(@if_not f64 in [$($skip),*] {
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> { Ok($val) }
        });
        fallback_json_visitors!(@emit $val; [$($rest),*]; [$($skip),*]);
    };
    (@emit $val:expr; [str $(, $rest:ident)*]; [$($skip:ident),*]) => {
        fallback_json_visitors!(@if_not str in [$($skip),*] {
            fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> { Ok($val) }
        });
        fallback_json_visitors!(@emit $val; [$($rest),*]; [$($skip),*]);
    };
    (@emit $val:expr; [seq $(, $rest:ident)*]; [$($skip:ident),*]) => {
        fallback_json_visitors!(@if_not seq in [$($skip),*] {
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok($val)
            }
        });
        fallback_json_visitors!(@emit $val; [$($rest),*]; [$($skip),*]);
    };
    (@emit $val:expr; [map $(, $rest:ident)*]; [$($skip:ident),*]) => {
        fallback_json_visitors!(@if_not map in [$($skip),*] {
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok($val)
            }
        });
        fallback_json_visitors!(@emit $val; [$($rest),*]; [$($skip),*]);
    };
    (@if_not $target:ident in [] { $($body:tt)* }) => { $($body)* };
    (@if_not $target:ident in [$head:ident $(, $tail:ident)*] { $($body:tt)* }) => {
        fallback_json_visitors!(@eq $target $head { } { fallback_json_visitors!(@if_not $target in [$($tail),*] { $($body)* }); });
    };
    (@eq unit unit { $($t:tt)* } { $($f:tt)* }) => { $($t)* };
    (@eq none none { $($t:tt)* } { $($f:tt)* }) => { $($t)* };
    (@eq bool bool { $($t:tt)* } { $($f:tt)* }) => { $($t)* };
    (@eq i64 i64 { $($t:tt)* } { $($f:tt)* }) => { $($t)* };
    (@eq u64 u64 { $($t:tt)* } { $($f:tt)* }) => { $($t)* };
    (@eq f64 f64 { $($t:tt)* } { $($f:tt)* }) => { $($t)* };
    (@eq str str { $($t:tt)* } { $($f:tt)* }) => { $($t)* };
    (@eq seq seq { $($t:tt)* } { $($f:tt)* }) => { $($t)* };
    (@eq map map { $($t:tt)* } { $($f:tt)* }) => { $($t)* };
    (@eq $a:ident $b:ident { $($t:tt)* } { $($f:tt)* }) => { $($f)* };
}

/// Generates a zero-allocation key enum for `MapAccess::next_key` so escaped JSON keys never fail.
macro_rules! field_enum {
    ($name:ident { $($lit:literal => $var:ident),+ $(,)? }) => {
        enum $name {
            $($var,)+
            Ignore,
        }
        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                struct KeyVisitor;
                impl<'de> Visitor<'de> for KeyVisitor {
                    type Value = $name;
                    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        f.write_str("a field name")
                    }
                    fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                        Ok(match v {
                            $($lit => $name::$var,)+
                            _ => $name::Ignore,
                        })
                    }
                }
                deserializer.deserialize_identifier(KeyVisitor)
            }
        }
    };
}

field_enum!(RowField {
    "type" => Type,
    "subtype" => Subtype,
    "uuid" => Uuid,
    "parentUuid" => ParentUuid,
    "copyOf" => CopyOf,
    "sessionId" => SessionId,
    "isSidechain" => IsSidechain,
    "isCompactSummary" => IsCompactSummary,
    "isMeta" => IsMeta,
    "rowSource" => RowSource,
    "customTitle" => CustomTitle,
    "operation" => Operation,
    "content" => Content,
    "message" => Message,
    "compactMetadata" => CompactMetadata,
    "compact_metadata" => CompactMetadataSnake,
});

field_enum!(CompactMetadataField {
    "preservedSegment" => PreservedSegment,
    "preserved_segment" => PreservedSegmentSnake,
    "preservedMessages" => PreservedMessages,
    "preserved_messages" => PreservedMessagesSnake,
});

field_enum!(MessageField {
    "id" => Id,
    "stop_reason" => StopReason,
    "model" => Model,
    "content" => Content,
});

field_enum!(BlockField {
    "type" => Type,
    "id" => Id,
    "tool_use_id" => ToolUseId,
    "text" => Text,
});

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum ParentUuid {
    #[default]
    NoneOrNull,
    Uuid(String),
    Invalid,
}

impl<'de> Deserialize<'de> for ParentUuid {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ParentVisitor;
        impl<'de> Visitor<'de> for ParentVisitor {
            type Value = ParentUuid;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a parent UUID")
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(ParentUuid::NoneOrNull)
            }
            fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(ParentUuid::NoneOrNull)
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(ParentUuid::Uuid(v.to_string()))
            }
            fn visit_string<E: de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(ParentUuid::Uuid(v))
            }
            fallback_json_visitors!(ParentUuid::Invalid; unit, none, str);
        }
        deserializer.deserialize_any(ParentVisitor)
    }
}

#[derive(Default)]
struct OptStr(Option<String>);

impl<'de> Deserialize<'de> for OptStr {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct OptStrVisitor;
        impl<'de> Visitor<'de> for OptStrVisitor {
            type Value = OptStr;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(OptStr(Some(v.to_string())))
            }
            fn visit_string<E: de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(OptStr(Some(v)))
            }
            fallback_json_visitors!(OptStr(None); str);
        }
        deserializer.deserialize_any(OptStrVisitor)
    }
}

#[derive(Default)]
struct OptBool(bool);

impl<'de> Deserialize<'de> for OptBool {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct OptBoolVisitor;
        impl<'de> Visitor<'de> for OptBoolVisitor {
            type Value = OptBool;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> Result<Self::Value, E> {
                Ok(OptBool(v))
            }
            fallback_json_visitors!(OptBool(false); bool);
        }
        deserializer.deserialize_any(OptBoolVisitor)
    }
}

#[derive(Default)]
struct SummaryLeadFlag(bool);

impl<'de> Deserialize<'de> for SummaryLeadFlag {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct LeadVisitor;
        impl<'de> Visitor<'de> for LeadVisitor {
            type Value = SummaryLeadFlag;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(SummaryLeadFlag(v.starts_with(SUMMARY_LEAD)))
            }
            fallback_json_visitors!(SummaryLeadFlag(false); str);
        }
        deserializer.deserialize_any(LeadVisitor)
    }
}

struct QueueContentAllowed(bool);

impl Default for QueueContentAllowed {
    fn default() -> Self {
        Self(true)
    }
}

impl<'de> Deserialize<'de> for QueueContentAllowed {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct QueueVisitor;
        impl<'de> Visitor<'de> for QueueVisitor {
            type Value = QueueContentAllowed;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_str<E: de::Error>(self, text: &str) -> Result<Self::Value, E> {
                Ok(QueueContentAllowed(
                    text == "/compact" || text.starts_with(LOST_TASK),
                ))
            }
            fallback_json_visitors!(QueueContentAllowed(true); str);
        }
        deserializer.deserialize_any(QueueVisitor)
    }
}

#[derive(Default)]
struct ContentBlockMeta {
    kind: Option<String>,
    id: Option<String>,
    tool_use_id: Option<String>,
    starts_with_summary_lead: bool,
}

impl<'de> Deserialize<'de> for ContentBlockMeta {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct BlockVisitor;
        impl<'de> Visitor<'de> for BlockVisitor {
            type Value = ContentBlockMeta;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a content block")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut block = ContentBlockMeta::default();
                while let Some(field) = map.next_key::<BlockField>()? {
                    match field {
                        BlockField::Type => block.kind = map.next_value::<OptStr>()?.0,
                        BlockField::Id => block.id = map.next_value::<OptStr>()?.0,
                        BlockField::ToolUseId => block.tool_use_id = map.next_value::<OptStr>()?.0,
                        BlockField::Text => {
                            block.starts_with_summary_lead = map.next_value::<SummaryLeadFlag>()?.0;
                        }
                        BlockField::Ignore => {
                            let _ = map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(block)
            }
            fallback_json_visitors!(ContentBlockMeta::default(); map);
        }
        deserializer.deserialize_any(BlockVisitor)
    }
}

#[derive(Default)]
struct ContentSummary {
    tool_use_ids: Vec<String>,
    tool_result_ids: Vec<String>,
    starts_with_summary_lead: bool,
    is_compaction_command_text: bool,
}

impl<'de> Deserialize<'de> for ContentSummary {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ContentVisitor;
        impl<'de> Visitor<'de> for ContentVisitor {
            type Value = ContentSummary;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("message content")
            }
            fn visit_str<E: de::Error>(self, text: &str) -> Result<Self::Value, E> {
                Ok(ContentSummary {
                    tool_use_ids: Vec::new(),
                    tool_result_ids: Vec::new(),
                    starts_with_summary_lead: text.starts_with(SUMMARY_LEAD),
                    is_compaction_command_text: text.starts_with("<local-command")
                        || text.starts_with("<command-name>/compact</command-name>")
                        || text.starts_with("<command-message>")
                        || text.starts_with(LOST_TASK),
                })
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut out = ContentSummary::default();
                let mut index = 0usize;
                while let Some(block) = seq.next_element::<ContentBlockMeta>()? {
                    if index == 0 && block.starts_with_summary_lead {
                        out.starts_with_summary_lead = true;
                    }
                    match block.kind.as_deref() {
                        Some("tool_use") => {
                            if let Some(id) = block.id {
                                out.tool_use_ids.push(id);
                            }
                        }
                        Some("tool_result") => {
                            if let Some(id) = block.tool_use_id {
                                out.tool_result_ids.push(id);
                            }
                        }
                        _ => {}
                    }
                    index += 1;
                }
                Ok(out)
            }
            fallback_json_visitors!(ContentSummary::default(); str, seq);
        }
        deserializer.deserialize_any(ContentVisitor)
    }
}

#[derive(Default)]
struct MessageMeta {
    id: Option<String>,
    stop_reason: Option<String>,
    model: Option<String>,
    content: ContentSummary,
}

impl<'de> Deserialize<'de> for MessageMeta {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct MsgVisitor;
        impl<'de> Visitor<'de> for MsgVisitor {
            type Value = MessageMeta;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a message object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut msg = MessageMeta::default();
                while let Some(field) = map.next_key::<MessageField>()? {
                    match field {
                        MessageField::Id => msg.id = map.next_value::<OptStr>()?.0,
                        MessageField::StopReason => msg.stop_reason = map.next_value::<OptStr>()?.0,
                        MessageField::Model => msg.model = map.next_value::<OptStr>()?.0,
                        MessageField::Content => {
                            msg.content = map.next_value::<ContentSummary>()?
                        }
                        MessageField::Ignore => {
                            let _ = map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(msg)
            }
            fallback_json_visitors!(MessageMeta::default(); map);
        }
        deserializer.deserialize_any(MsgVisitor)
    }
}

#[derive(Default)]
struct NonEmptyJsonValue(bool);

impl<'de> Deserialize<'de> for NonEmptyJsonValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct NonEmptyVisitor;
        impl<'de> Visitor<'de> for NonEmptyVisitor {
            type Value = NonEmptyJsonValue;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(NonEmptyJsonValue(false))
            }
            fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(NonEmptyJsonValue(false))
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> Result<Self::Value, E> {
                Ok(NonEmptyJsonValue(v))
            }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(NonEmptyJsonValue(true))
            }
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(NonEmptyJsonValue(true))
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(NonEmptyJsonValue(true))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(NonEmptyJsonValue(!v.is_empty()))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut any = false;
                while seq.next_element::<IgnoredAny>()?.is_some() {
                    any = true;
                }
                Ok(NonEmptyJsonValue(any))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut any = false;
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {
                    any = true;
                }
                Ok(NonEmptyJsonValue(any))
            }
        }
        deserializer.deserialize_any(NonEmptyVisitor)
    }
}

#[derive(Default)]
struct CompactMetadataMeta {
    has_preserved: bool,
}

impl<'de> Deserialize<'de> for CompactMetadataMeta {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct MetaVisitor;
        impl<'de> Visitor<'de> for MetaVisitor {
            type Value = CompactMetadataMeta;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a compactMetadata object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut has_preserved = false;
                while let Some(field) = map.next_key::<CompactMetadataField>()? {
                    match field {
                        CompactMetadataField::PreservedSegment
                        | CompactMetadataField::PreservedSegmentSnake
                        | CompactMetadataField::PreservedMessages
                        | CompactMetadataField::PreservedMessagesSnake => {
                            if map.next_value::<NonEmptyJsonValue>()?.0 {
                                has_preserved = true;
                            }
                        }
                        CompactMetadataField::Ignore => {
                            let _ = map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(CompactMetadataMeta { has_preserved })
            }
            fallback_json_visitors!(CompactMetadataMeta::default(); map);
        }
        deserializer.deserialize_any(MetaVisitor)
    }
}

/// Lightweight metadata extracted from one transcript JSONL row while skipping large payloads
/// (base64 screenshots, tool outputs, message text) in place via `IgnoredAny`.
struct RowMeta {
    kind: Option<String>,
    subtype: Option<String>,
    uuid: Option<String>,
    parent_uuid: ParentUuid,
    copy_of: Option<String>,
    session_id: Option<String>,
    is_sidechain: bool,
    is_compact_summary: bool,
    is_meta: bool,
    row_source: Option<String>,
    custom_title: Option<String>,
    operation: Option<String>,
    queue_content_allowed: bool,
    /// True when a `compact_boundary` names kept messages before itself (`preservedSegment` or
    /// `preservedMessages`), which Claude links in from earlier lines on resume.
    has_preserved_pre_boundary: bool,
    message: MessageMeta,
    byte_offset: u64,
    byte_len: u64,
}

impl Default for RowMeta {
    fn default() -> Self {
        Self {
            kind: None,
            subtype: None,
            uuid: None,
            parent_uuid: ParentUuid::NoneOrNull,
            copy_of: None,
            session_id: None,
            is_sidechain: false,
            is_compact_summary: false,
            is_meta: false,
            row_source: None,
            custom_title: None,
            operation: None,
            queue_content_allowed: true,
            has_preserved_pre_boundary: false,
            message: MessageMeta::default(),
            byte_offset: 0,
            byte_len: 0,
        }
    }
}

impl<'de> Deserialize<'de> for RowMeta {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct RowVisitor;
        impl<'de> Visitor<'de> for RowVisitor {
            type Value = RowMeta;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a JSON object row")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut row = RowMeta::default();
                while let Some(field) = map.next_key::<RowField>()? {
                    match field {
                        RowField::Type => row.kind = map.next_value::<OptStr>()?.0,
                        RowField::Subtype => row.subtype = map.next_value::<OptStr>()?.0,
                        RowField::Uuid => row.uuid = map.next_value::<OptStr>()?.0,
                        RowField::ParentUuid => row.parent_uuid = map.next_value::<ParentUuid>()?,
                        RowField::CopyOf => row.copy_of = map.next_value::<OptStr>()?.0,
                        RowField::SessionId => row.session_id = map.next_value::<OptStr>()?.0,
                        RowField::IsSidechain => row.is_sidechain = map.next_value::<OptBool>()?.0,
                        RowField::IsCompactSummary => {
                            row.is_compact_summary = map.next_value::<OptBool>()?.0;
                        }
                        RowField::IsMeta => row.is_meta = map.next_value::<OptBool>()?.0,
                        RowField::RowSource => row.row_source = map.next_value::<OptStr>()?.0,
                        RowField::CustomTitle => row.custom_title = map.next_value::<OptStr>()?.0,
                        RowField::Operation => row.operation = map.next_value::<OptStr>()?.0,
                        RowField::Content => {
                            row.queue_content_allowed = map.next_value::<QueueContentAllowed>()?.0;
                        }
                        RowField::Message => row.message = map.next_value::<MessageMeta>()?,
                        RowField::CompactMetadata | RowField::CompactMetadataSnake => {
                            row.has_preserved_pre_boundary |=
                                map.next_value::<CompactMetadataMeta>()?.has_preserved;
                        }
                        RowField::Ignore => {
                            let _ = map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(row)
            }
        }
        // Only JSON objects are valid transcript rows (matching `entry.is_object()`).
        deserializer.deserialize_map(RowVisitor)
    }
}

impl RowMeta {
    fn is_chain_entry(&self) -> bool {
        self.uuid.is_some()
            && self
                .kind
                .as_deref()
                .is_some_and(|kind| CHAIN_TYPES.contains(&kind))
            && !self.is_sidechain
    }

    fn is_compact_boundary(&self) -> bool {
        self.kind.as_deref() == Some("system")
            && self.subtype.as_deref() == Some("compact_boundary")
    }

    fn is_compaction_entry(&self) -> bool {
        self.is_compact_boundary()
            || self.is_compact_summary
            || (self.row_source.as_deref() == Some("hook")
                && self.kind.as_deref() == Some("user")
                && self.message.content.starts_with_summary_lead)
            || self.copy_of.is_some()
    }

    fn is_completed_entry(&self) -> bool {
        match self.kind.as_deref() {
            Some("user") => !self.message.content.tool_result_ids.is_empty(),
            Some("assistant") => self
                .message
                .stop_reason
                .as_deref()
                .is_some_and(|reason| reason != "tool_use"),
            _ => false,
        }
    }

    fn assistant_message_id(&self) -> Option<&str> {
        (self.kind.as_deref() == Some("assistant"))
            .then_some(self.message.id.as_deref())
            .flatten()
    }

    fn is_copy_title(&self) -> bool {
        self.kind.as_deref() == Some("custom-title")
            && self.custom_title.as_deref() == Some(COPY_TITLE)
    }

    fn is_untouched_after_row(&self) -> bool {
        if self.is_sidechain {
            return true;
        }
        match self.kind.as_deref() {
            Some("assistant") => self.message.model.as_deref() == Some("<synthetic>"),
            Some("user") => {
                self.is_compact_summary
                    || self.is_meta
                    || self.message.content.is_compaction_command_text
            }
            Some("queue-operation") => {
                self.operation.as_deref() != Some("enqueue") || self.queue_content_allowed
            }
            _ => true,
        }
    }
}

fn scan_transcript_file(path: &Path, live: bool) -> Option<Vec<RowMeta>> {
    let file = File::open(path).ok()?;
    let mut reader = BufReader::with_capacity(128 * 1024, file);
    let mut entries = Vec::new();
    let mut line = String::new();
    let mut offset = 0u64;
    loop {
        line.clear();
        let read = reader.read_line(&mut line).ok()?;
        if read == 0 {
            break;
        }
        let byte_len = read as u64;
        if !line.trim().is_empty() {
            match serde_json::from_str::<RowMeta>(&line) {
                Ok(mut meta) => {
                    meta.byte_offset = offset;
                    meta.byte_len = byte_len;
                    entries.push(meta);
                }
                Err(_) if live && !line.ends_with('\n') => break,
                Err(_) => return None,
            }
        }
        offset = offset.saturating_add(byte_len);
    }
    Some(entries)
}

fn active_chain_meta(entries: &[RowMeta]) -> Option<Vec<usize>> {
    let mut by_uuid: HashMap<&str, usize> = HashMap::new();
    let mut copies: HashMap<&str, &str> = HashMap::new();
    let mut head: Option<usize> = None;
    for (index, entry) in entries.iter().enumerate() {
        let Some(uuid) = entry.uuid.as_deref() else {
            continue;
        };
        if entry.is_sidechain {
            continue;
        }
        by_uuid.insert(uuid, index);
        if let Some(original) = entry.copy_of.as_deref() {
            copies.insert(original, uuid);
        }
        if entry.is_chain_entry() {
            head = Some(index);
        }
    }
    let mut chain = Vec::new();
    let mut steps = 0usize;
    let mut current = head;
    while let Some(index) = current {
        let entry = &entries[index];
        if entry.is_chain_entry() {
            chain.push(index);
        }
        steps += 1;
        if steps > by_uuid.len() {
            return None;
        }
        match &entry.parent_uuid {
            ParentUuid::NoneOrNull => break,
            ParentUuid::Uuid(parent) => {
                let parent = entry
                    .copy_of
                    .as_deref()
                    .and_then(|_| copies.get(parent.as_str()).copied())
                    .unwrap_or(parent.as_str());
                current = Some(*by_uuid.get(parent)?);
            }
            ParentUuid::Invalid => return None,
        }
    }
    chain.reverse();
    Some(chain)
}

fn cut_index_meta(entries: &[RowMeta], chain: &[usize]) -> Option<usize> {
    let chain_messages: HashSet<&str> = chain
        .iter()
        .filter_map(|&index| entries[index].assistant_message_id())
        .collect();
    let mut calls_of: HashMap<&str, HashSet<&str>> = HashMap::new();
    for entry in entries {
        if entry.is_sidechain {
            continue;
        }
        if let Some(id) = entry.assistant_message_id() {
            calls_of.entry(id).or_default().extend(
                entry
                    .message
                    .content
                    .tool_use_ids
                    .iter()
                    .map(String::as_str),
            );
        }
    }
    let parallel_calls: HashSet<&str> = calls_of
        .values()
        .filter(|ids| ids.len() > 1)
        .flat_map(|ids| ids.iter().copied())
        .collect();
    let mut answered: HashSet<&str> = HashSet::new();
    let mut open: HashSet<&str> = HashSet::new();
    let mut read = 0usize;
    let mut cut: Option<usize> = None;
    // The last result of a message with several calls, and that message, until the next message
    // shows that no more of its calls follow.
    let mut group_end: Option<(usize, Option<&str>)> = None;
    let mut calls_message: Option<&str> = None;
    for &at in chain {
        while read <= at {
            let seen = &entries[read];
            read += 1;
            if seen.is_sidechain {
                continue;
            }
            answered.extend(
                seen.message
                    .content
                    .tool_result_ids
                    .iter()
                    .map(String::as_str),
            );
            if seen
                .assistant_message_id()
                .is_some_and(|id| chain_messages.contains(id))
            {
                open.extend(seen.message.content.tool_use_ids.iter().map(String::as_str));
            }
        }
        let entry = &entries[at];
        if let Some(id) = entry.assistant_message_id() {
            if let Some((end, _)) = group_end.take_if(|(_, message)| *message != Some(id)) {
                // `open` has this entry's own calls already; one of an earlier message left
                // without its result means that message is not whole at `end`.
                let own = calls_of.get(id);
                let left = |call: &&str| {
                    !answered.contains(call) && !own.is_some_and(|own| own.contains(call))
                };
                if !open.iter().any(left) {
                    cut = Some(end);
                }
            }
            calls_message = Some(id);
        }
        open.extend(
            entry
                .message
                .content
                .tool_use_ids
                .iter()
                .map(String::as_str),
        );
        open.retain(|id| !answered.contains(id));
        if !open.is_empty() {
            group_end = None;
        }
        let parallel_result = entry
            .message
            .content
            .tool_result_ids
            .iter()
            .any(|id| parallel_calls.contains(id.as_str()));
        if open.is_empty() && entry.is_completed_entry() {
            if parallel_result {
                group_end = Some((at, calls_message));
            } else {
                cut = Some(at);
                group_end = None;
            }
        }
    }
    let cut_index = cut?;
    let compacted_after = entries[cut_index + 1..]
        .iter()
        .any(RowMeta::is_compaction_entry);
    (!compacted_after).then_some(cut_index)
}

/// Checks whether walking the active branch backwards from `cut_index` to `root_index` stays
/// strictly inside `root_index..=cut_index` after remapping `copyOf` parents inside that slice.
fn slice_chain_self_contained(
    entries: &[RowMeta],
    root_index: usize,
    cut_index: usize,
    remap: &HashMap<String, String>,
) -> bool {
    let mut by_uuid: HashMap<&str, usize> = HashMap::new();
    for (offset, entry) in entries[root_index..=cut_index].iter().enumerate() {
        if !entry.is_sidechain {
            if let Some(uuid) = entry.uuid.as_deref() {
                by_uuid.insert(uuid, root_index + offset);
            }
        }
    }
    let mut steps = 0usize;
    let mut current = cut_index;
    loop {
        if current == root_index {
            return entries[root_index].parent_uuid == ParentUuid::NoneOrNull;
        }
        steps += 1;
        if steps > by_uuid.len() {
            return false;
        }
        let entry = &entries[current];
        let ParentUuid::Uuid(parent) = &entry.parent_uuid else {
            return false;
        };
        let parent = entry
            .copy_of
            .as_deref()
            .and_then(|_| remap.get(parent.as_str()).map(String::as_str))
            .unwrap_or(parent.as_str());
        let Some(&next) = by_uuid.get(parent) else {
            return false;
        };
        if next < root_index || next > cut_index {
            return false;
        }
        current = next;
    }
}

/// Single streaming pass over `source_path` that finds the cut point, decides whether the copy
/// can start at the active branch's newest `compact_boundary` (`CopyScope::FromLastCompaction`),
/// and computes the copy's estimated byte size before a single byte is written.
pub(crate) fn plan_copy_file(source_path: &Path, scope: CopyScope) -> Option<CopyPlan> {
    let entries = scan_transcript_file(source_path, true)?;
    let chain = active_chain_meta(&entries)?;
    let cut_entry_index = cut_index_meta(&entries, &chain)?;
    let cut = entries[cut_entry_index].uuid.clone()?;
    let source_session_id = entries[cut_entry_index].session_id.clone()?;

    let mut start_entry_index = 0usize;
    let mut shortened = false;
    let mut copy_of_remap: HashMap<String, String> = HashMap::new();

    if scope == CopyScope::FromLastCompaction {
        if let Some(&root_index) = chain.first() {
            if root_index > 0
                && root_index < cut_entry_index
                && entries[root_index].is_compact_boundary()
                && entries[root_index].parent_uuid == ParentUuid::NoneOrNull
                && !entries[root_index].has_preserved_pre_boundary
            {
                let mut remap: HashMap<String, String> = HashMap::new();
                for entry in &entries[root_index..=cut_entry_index] {
                    if entry.is_chain_entry() {
                        if let (Some(original), Some(uuid)) =
                            (entry.copy_of.as_deref(), entry.uuid.as_deref())
                        {
                            remap.insert(original.to_string(), uuid.to_string());
                        }
                    }
                }
                if slice_chain_self_contained(&entries, root_index, cut_entry_index, &remap) {
                    start_entry_index = root_index;
                    shortened = true;
                    copy_of_remap = remap;
                }
            }
        }
    }

    let mut chain_mask = Vec::with_capacity(cut_entry_index - start_entry_index + 1);
    let mut estimated_copy_bytes = 512u64;
    for entry in &entries[start_entry_index..=cut_entry_index] {
        let keep = entry.is_chain_entry();
        chain_mask.push(keep);
        if keep {
            estimated_copy_bytes = estimated_copy_bytes.saturating_add(entry.byte_len + 32);
        }
    }

    Some(CopyPlan {
        cut,
        source_session_id,
        start_offset: entries[start_entry_index].byte_offset,
        start_entry_index,
        cut_entry_index,
        shortened,
        estimated_copy_bytes,
        chain_mask,
        copy_of_remap,
    })
}

/// Streams qualifying rows for `plan` from `source_path` directly into a buffered `copy_path`,
/// seeking straight to `plan.start_offset` so pre-compaction history is neither read nor copied.
/// Cleans up `copy_path` on any error.
pub(crate) fn write_copy_from_plan(
    source_path: &Path,
    copy_path: &Path,
    plan: &CopyPlan,
    copy_session_id: &str,
) -> io::Result<u64> {
    let result = write_copy_from_plan_inner(source_path, copy_path, plan, copy_session_id);
    if result.is_err() {
        let _ = fs::remove_file(copy_path);
    }
    result
}

fn write_copy_from_plan_inner(
    source_path: &Path,
    copy_path: &Path,
    plan: &CopyPlan,
    copy_session_id: &str,
) -> io::Result<u64> {
    let mut source_file = File::open(source_path)?;
    source_file.seek(SeekFrom::Start(plan.start_offset))?;
    let mut reader = BufReader::with_capacity(128 * 1024, source_file);
    let out_file = File::create(copy_path)?;
    let mut writer = BufWriter::with_capacity(256 * 1024, out_file);

    let mut line = String::new();
    let mut entry_index = plan.start_entry_index;
    let mut saw_cut = false;

    while entry_index <= plan.cut_entry_index {
        line.clear();
        let read = reader.read_line(&mut line)?;
        if read == 0 {
            break;
        }
        if line.trim().is_empty() {
            continue;
        }
        let mask_index = entry_index - plan.start_entry_index;
        let is_first = entry_index == plan.start_entry_index;
        let is_cut = entry_index == plan.cut_entry_index;
        if plan.chain_mask.get(mask_index).copied().unwrap_or(false) {
            let mut row: Value = serde_json::from_str(&line).map_err(|err| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("source transcript line could not be parsed: {err}"),
                )
            })?;
            if is_cut {
                if uuid_of(&row) != Some(plan.cut.as_str()) {
                    return Err(io::Error::other(
                        "the chat's transcript changed while copying",
                    ));
                }
                saw_cut = true;
            }
            if is_chain_entry(&row) {
                if let Some(object) = row.as_object_mut() {
                    object.insert("sessionId".to_string(), json!(copy_session_id));
                    if let Some(result) = object
                        .get_mut("toolUseResult")
                        .and_then(Value::as_object_mut)
                    {
                        result.remove("backgroundTaskId");
                    }
                    if plan.shortened {
                        if is_first {
                            // Pre-compaction history is omitted, so never leave a dangling logical
                            // parent pointing before this boundary.
                            object.remove("logicalParentUuid");
                        }
                        if object.get("copyOf").is_some_and(Value::is_string) {
                            if let Some(parent) = object
                                .get("parentUuid")
                                .and_then(Value::as_str)
                                .and_then(|p| plan.copy_of_remap.get(p))
                                .cloned()
                            {
                                object.insert("parentUuid".to_string(), json!(parent));
                            }
                        }
                    }
                }
                serde_json::to_writer(&mut writer, &row).map_err(io::Error::other)?;
                writer.write_all(b"\n")?;
            }
        }
        entry_index += 1;
    }

    if !saw_cut {
        return Err(io::Error::other(
            "the chat's cut row was not reached while copying",
        ));
    }

    let title = json!({
        "type": "custom-title",
        "customTitle": COPY_TITLE,
        "sessionId": copy_session_id,
        "forkedFrom": { "sessionId": plan.source_session_id, "messageUuid": plan.cut },
    });
    serde_json::to_writer(&mut writer, &title).map_err(io::Error::other)?;
    writer.write_all(b"\n")?;
    writer.flush()?;
    let bytes = writer
        .into_inner()
        .map_err(|err| err.into_error())?
        .metadata()?
        .len();
    Ok(bytes)
}

/// Validates a compacted copy file in one streaming pass and extracts its in-place summary text
/// without keeping pre-cut rows (or large image payloads) in memory. Returns `None` when the file
/// is not an untouched compacted copy after `cut`, or `Some(summary)` when valid.
pub(crate) fn inspect_compacted_copy_file(
    copy_path: &Path,
    cut: &str,
    copy_session_id: &str,
    source_session_id: &str,
) -> Option<Option<String>> {
    let file = File::open(copy_path).ok()?;
    let mut reader = BufReader::with_capacity(128 * 1024, file);
    let mut line = String::new();
    let mut seen_copy_title = false;
    let mut seen_cut = false;
    let mut after_rows: Vec<Value> = Vec::new();

    loop {
        line.clear();
        let read = reader.read_line(&mut line).ok()?;
        if read == 0 {
            break;
        }
        if line.trim().is_empty() {
            continue;
        }
        if !seen_cut {
            let meta: RowMeta = serde_json::from_str(&line).ok()?;
            if meta.is_copy_title() {
                seen_copy_title = true;
            }
            if meta.uuid.as_deref() == Some(cut) {
                seen_cut = true;
            }
        } else {
            let entry: Value = serde_json::from_str(&line).ok()?;
            if !entry.is_object() {
                return None;
            }
            if is_copy_title(&entry) {
                seen_copy_title = true;
            }
            after_rows.push(entry);
        }
    }

    if !seen_cut || !seen_copy_title {
        return None;
    }
    let boundary = after_rows.iter().rposition(|entry| {
        str_field(entry, "type") == Some("system")
            && str_field(entry, "subtype") == Some("compact_boundary")
    })?;
    let summarized = after_rows[boundary + 1..].iter().any(|entry| {
        is_chain_entry(entry) && entry.get("isCompactSummary") == Some(&Value::Bool(true))
    });
    if !summarized || !is_untouched_after(&after_rows) {
        return None;
    }
    let summary =
        summary_text_from_after_cut(&after_rows, copy_session_id, source_session_id, false);
    Some(summary)
}

/// Streaming version of [`super::claude_prepared_compaction::holds_only_the_copy`] that checks a
/// copy file line-by-line with [`RowMeta`] so cleanup never loads a multi-GiB copy into memory.
pub(crate) fn holds_only_the_copy_file(copy_path: &Path, cut: &str) -> bool {
    let Ok(file) = File::open(copy_path) else {
        return false;
    };
    let mut reader = BufReader::with_capacity(128 * 1024, file);
    let mut line = String::new();
    let mut seen_copy_title = false;
    let mut seen_cut = false;

    loop {
        line.clear();
        let Ok(read) = reader.read_line(&mut line) else {
            return false;
        };
        if read == 0 {
            break;
        }
        if line.trim().is_empty() {
            continue;
        }
        let meta = match serde_json::from_str::<RowMeta>(&line) {
            Ok(meta) => meta,
            Err(_) if !line.ends_with('\n') => break,
            Err(_) => return false,
        };
        if meta.is_copy_title() {
            seen_copy_title = true;
        }
        if !seen_cut {
            if meta.uuid.as_deref() == Some(cut) {
                seen_cut = true;
            }
        } else if !meta.is_untouched_after_row() {
            return false;
        }
    }

    seen_cut && seen_copy_title
}
