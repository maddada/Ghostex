//! The reverse of a snapshot: the rows a machine holds, written back out as one
//! `PresentationSnapshot`.
//!
//! CDXC:RemoteMachines 2026-09-21 WHY:
//! The last-seen copy of an offline remote machine is stored as a whole
//! `GxserverPresentationSnapshot`, the same shape the stream delivers, so the store has to be able
//! to hand one back. That is a decoding question rather than a serializing one: the value the old
//! sidebar writes is what the old sidebar reads, and both are still live, so a copy that dropped a
//! field or reordered an array would be a different payload for the same key and the two writers
//! would flip the row between them on every publish.
//!
//! **What makes the two bytewise equal is the ARRAY ORDER, and it is the daemon's own.** Projects
//! and groups keep the `(sortKey, id)` order [`super::loaded`] already sorts them into; sessions
//! are written in `(projectId, groupId, sortKey, sessionId)` order, which is the key sequence
//! `orderPresentationSessions` (`packages/shared/gxserver-presentation-cache.ts`) re-sorts the
//! TypeScript cache into after every delta. Byte order rather than `localeCompare`, for the reason
//! on `sort_projects`: the daemon orders by byte order and the store follows the daemon.
//!
//! **What is NOT written, on purpose.** The local overlays (a pending sleep, a local hide, a
//! manual reorder's predicted row) are this client's guesses about a machine, not the machine, and
//! a copy read back next run must start from what the daemon said. Rows a snapshot could not parse
//! (`Rows::skipped`) are not written back either: the store does not hold them.
//!
//! SEE-ALSO: apps/desktop/src/app/gx_store/remote_last_seen.rs (the only caller today),
//! packages/gx-core/src/presentation_store/apply.rs (`seed_last_seen`, which reads one back in).

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::ops::Range;

use ghostex_gx_protocol::{PresentationSession, PresentationSnapshot};
use serde::ser::{
    self, Serialize, SerializeMap, SerializeSeq, SerializeStruct, SerializeStructVariant,
    SerializeTuple, SerializeTupleStruct, SerializeTupleVariant, Serializer,
};
use serde_json::{Number, Value};

use super::store::MachinePresentation;

/// Largest integer magnitude IEEE 754 `f64` represents without rounding (`2^53`).
/// Every integer within `[-MAX_SAFE_INT, MAX_SAFE_INT]` is exact as an `f64` and has at most 16
/// decimal digits (well below ECMAScript's `1e21` exponent cutoff), so formatting it directly as a
/// base-10 integer produces the exact same bytes as `js_number(value as f64)`.
const MAX_SAFE_INT: i64 = 9_007_199_254_740_992;
const MAX_SAFE_UINT: u64 = 9_007_199_254_740_992;

/// A snapshot as the stored copy holds it: JSON with every object's keys in byte order.
///
/// CDXC:RemoteMachines 2026-09-21 WHY:
/// The order is not cosmetic and it is not `serde_json`'s to decide. gxserver builds its frames
/// with `json!` into a `BTreeMap`, so every object reaches the wire in byte order, and
/// `JSON.stringify` of the parsed object keeps it, which is the order the old sidebar's copy of
/// this key is written in. A Rust struct serializes in DECLARATION order, and the desktop binary
/// turns `serde_json`'s map into an `IndexMap` (gpui pulls in the `preserve_order` feature), so
/// nothing about the default output is the daemon's order. Sorting here makes the two writers
/// produce the same bytes for the same rows, which is what lets the write be skipped instead of
/// flipping the row and its `updatedAt` on every publish.
///
/// Streams straight through a custom `serde::Serializer` into reusable depth-indexed buffers
/// instead of allocating an intermediate `serde_json::Value` DOM tree, while preserving byte-sorted
/// object keys, `JSON.stringify` escaping, and ECMAScript `Number::toString` formatting.
///
/// The top-level fields of `PresentationSnapshot` are emitted directly in byte order so the large
/// `sessions`/`projects` arrays stream straight into the output string without a whole-snapshot
/// staging copy; exhaustive destructuring keeps the list compile-checked against the struct.
pub fn snapshot_storage_json(snapshot: &PresentationSnapshot) -> String {
    let estimated_bytes = snapshot
        .sessions
        .len()
        .saturating_mul(3072)
        .saturating_add(snapshot.projects.len().saturating_mul(768))
        .saturating_add(snapshot.groups.len().saturating_mul(256))
        .saturating_add(4096);
    let mut writer = CanonicalWriter::with_capacity(estimated_bytes);
    match write_presentation_snapshot(&mut writer, snapshot) {
        Ok(()) => writer.into_string(),
        Err(_) => "null".to_string(),
    }
}

fn write_presentation_snapshot(
    writer: &mut CanonicalWriter,
    snapshot: &PresentationSnapshot,
) -> Result<(), CanonicalSerError> {
    let PresentationSnapshot {
        revision,
        generated_at,
        projects,
        groups,
        sessions,
        capabilities,
        auto_settle_after_days,
        workspace_groups,
        sidebar_project_collections,
        sidebar_spaces,
        sidebar_spaces_enabled,
        custom_session_tags,
        sidebar_workspaces,
        extension_panels,
        chat_extensions,
        icons_by_ref,
    } = snapshot;

    let mut first = true;
    writer.buf().push('{');

    let mut emit_field = |key: &str,
                          value: &dyn Fn(&mut CanonicalWriter) -> Result<(), CanonicalSerError>|
     -> Result<(), CanonicalSerError> {
        if !first {
            writer.buf().push(',');
        }
        first = false;
        write_string(writer.buf(), key);
        writer.buf().push(':');
        value(writer)
    };

    // Strict ASCII byte order of all `PresentationSnapshot` wire keys.
    if !auto_settle_after_days.is_absent() {
        emit_field("autoSettleAfterDays", &|w| {
            auto_settle_after_days.serialize(w)
        })?;
    }
    if let Some(value) = capabilities {
        emit_field("capabilities", &|w| value.serialize(w))?;
    }
    if let Some(value) = chat_extensions {
        emit_field("chatExtensions", &|w| value.serialize(w))?;
    }
    if let Some(value) = custom_session_tags {
        emit_field("customSessionTags", &|w| value.serialize(w))?;
    }
    if let Some(value) = extension_panels {
        emit_field("extensionPanels", &|w| value.serialize(w))?;
    }
    emit_field("generatedAt", &|w| generated_at.serialize(w))?;
    emit_field("groups", &|w| groups.serialize(w))?;
    if let Some(value) = icons_by_ref {
        emit_field("iconsByRef", &|w| value.serialize(w))?;
    }
    emit_field("projects", &|w| projects.serialize(w))?;
    emit_field("revision", &|w| revision.serialize(w))?;
    emit_field("sessions", &|w| sessions.serialize(w))?;
    if let Some(value) = sidebar_project_collections {
        emit_field("sidebarProjectCollections", &|w| value.serialize(w))?;
    }
    if let Some(value) = sidebar_spaces {
        emit_field("sidebarSpaces", &|w| value.serialize(w))?;
    }
    if let Some(value) = sidebar_spaces_enabled {
        emit_field("sidebarSpacesEnabled", &|w| value.serialize(w))?;
    }
    if let Some(value) = sidebar_workspaces {
        emit_field("sidebarWorkspaces", &|w| value.serialize(w))?;
    }
    if let Some(value) = workspace_groups {
        emit_field("workspaceGroups", &|w| value.serialize(w))?;
    }

    writer.buf().push('}');
    Ok(())
}

enum KeyRef {
    Static(&'static str),
    Buffered(Range<usize>),
}

struct ObjectEntry {
    key: KeyRef,
    val: Range<usize>,
}

impl ObjectEntry {
    #[inline]
    fn key_str<'a>(&self, child_buf: &'a str) -> &'a str {
        match &self.key {
            KeyRef::Static(key) => key,
            KeyRef::Buffered(range) => &child_buf[range.clone()],
        }
    }
}

#[derive(Debug)]
struct CanonicalSerError;

impl fmt::Display for CanonicalSerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("canonical JSON serialization failed")
    }
}

impl std::error::Error for CanonicalSerError {}

impl ser::Error for CanonicalSerError {
    fn custom<T: fmt::Display>(_msg: T) -> Self {
        Self
    }
}

/// Depth-stacked streaming JSON writer that sorts each object's keys in raw byte order using
/// reusable per-depth scratch buffers (one buffer per active nesting level instead of per object).
struct CanonicalWriter {
    buffers: Vec<String>,
    entries: Vec<Vec<ObjectEntry>>,
    depth: usize,
}

impl CanonicalWriter {
    fn with_capacity(initial_capacity: usize) -> Self {
        let mut buffers = Vec::with_capacity(8);
        buffers.push(String::with_capacity(initial_capacity));
        Self {
            buffers,
            entries: Vec::with_capacity(8),
            depth: 0,
        }
    }

    fn into_string(mut self) -> String {
        self.buffers.swap_remove(0)
    }

    #[inline]
    fn buf(&mut self) -> &mut String {
        &mut self.buffers[self.depth]
    }

    fn begin_object(&mut self, len_hint: Option<usize>) {
        let parent_depth = self.depth;
        let child_depth = parent_depth + 1;
        if self.buffers.len() <= child_depth {
            let cap = if child_depth == 1 { 4096 } else { 1024 };
            self.buffers.push(String::with_capacity(cap));
        } else {
            self.buffers[child_depth].clear();
        }
        if self.entries.len() <= parent_depth {
            self.entries
                .push(Vec::with_capacity(len_hint.unwrap_or(16).max(16)));
        } else {
            self.entries[parent_depth].clear();
        }
        self.depth = child_depth;
    }

    fn end_object(&mut self) {
        let child_depth = self.depth;
        let parent_depth = child_depth - 1;
        self.depth = parent_depth;

        let (parents, children) = self.buffers.split_at_mut(child_depth);
        let parent_buf = &mut parents[parent_depth];
        let child_buf = &mut children[0];
        let entries = &mut self.entries[parent_depth];

        if entries.is_empty() {
            parent_buf.push_str("{}");
            child_buf.clear();
            return;
        }

        // Fast check: skip sorting when fields already arrived in strictly ascending byte order.
        let mut strictly_sorted = true;
        for pair in entries.windows(2) {
            if pair[0].key_str(child_buf).as_bytes() >= pair[1].key_str(child_buf).as_bytes() {
                strictly_sorted = false;
                break;
            }
        }
        if !strictly_sorted {
            // Stable sort preserves insertion order so duplicate keys keep the last value,
            // matching `serde_json::Map::insert`.
            entries.sort_by(|left, right| {
                left.key_str(child_buf)
                    .as_bytes()
                    .cmp(right.key_str(child_buf).as_bytes())
            });
        }

        parent_buf.push('{');
        let mut first = true;
        let len = entries.len();
        for index in 0..len {
            let key = entries[index].key_str(child_buf);
            if !strictly_sorted
                && index + 1 < len
                && key.as_bytes() == entries[index + 1].key_str(child_buf).as_bytes()
            {
                continue;
            }
            if !first {
                parent_buf.push(',');
            }
            first = false;
            write_string(parent_buf, key);
            parent_buf.push(':');
            parent_buf.push_str(&child_buf[entries[index].val.clone()]);
        }
        parent_buf.push('}');

        entries.clear();
        child_buf.clear();
    }
}

struct SeqWriter<'a> {
    writer: &'a mut CanonicalWriter,
    first: bool,
    close_outer_object: bool,
}

impl<'a> SerializeSeq for SeqWriter<'a> {
    type Ok = ();
    type Error = CanonicalSerError;

    fn serialize_element<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Self::Error> {
        if !self.first {
            self.writer.buf().push(',');
        }
        self.first = false;
        value.serialize(&mut *self.writer)
    }

    fn end(self) -> Result<(), Self::Error> {
        self.writer.buf().push(']');
        if self.close_outer_object {
            self.writer.buf().push('}');
        }
        Ok(())
    }
}

impl<'a> SerializeTuple for SeqWriter<'a> {
    type Ok = ();
    type Error = CanonicalSerError;

    fn serialize_element<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Self::Error> {
        SerializeSeq::serialize_element(self, value)
    }

    fn end(self) -> Result<(), Self::Error> {
        SerializeSeq::end(self)
    }
}

impl<'a> SerializeTupleStruct for SeqWriter<'a> {
    type Ok = ();
    type Error = CanonicalSerError;

    fn serialize_field<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Self::Error> {
        SerializeSeq::serialize_element(self, value)
    }

    fn end(self) -> Result<(), Self::Error> {
        SerializeSeq::end(self)
    }
}

impl<'a> SerializeTupleVariant for SeqWriter<'a> {
    type Ok = ();
    type Error = CanonicalSerError;

    fn serialize_field<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Self::Error> {
        SerializeSeq::serialize_element(self, value)
    }

    fn end(self) -> Result<(), Self::Error> {
        SerializeSeq::end(self)
    }
}

struct ObjectWriter<'a> {
    writer: &'a mut CanonicalWriter,
    pending_key: Option<Range<usize>>,
    close_outer_object: bool,
}

impl<'a> SerializeStruct for ObjectWriter<'a> {
    type Ok = ();
    type Error = CanonicalSerError;

    fn serialize_field<T: ?Sized + Serialize>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        let depth = self.writer.depth;
        let val_start = self.writer.buffers[depth].len();
        value.serialize(&mut *self.writer)?;
        let val_end = self.writer.buffers[depth].len();
        self.writer.entries[depth - 1].push(ObjectEntry {
            key: KeyRef::Static(key),
            val: val_start..val_end,
        });
        Ok(())
    }

    fn end(self) -> Result<(), Self::Error> {
        self.writer.end_object();
        if self.close_outer_object {
            self.writer.buf().push('}');
        }
        Ok(())
    }
}

impl<'a> SerializeStructVariant for ObjectWriter<'a> {
    type Ok = ();
    type Error = CanonicalSerError;

    fn serialize_field<T: ?Sized + Serialize>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        SerializeStruct::serialize_field(self, key, value)
    }

    fn end(self) -> Result<(), Self::Error> {
        SerializeStruct::end(self)
    }
}

impl<'a> SerializeMap for ObjectWriter<'a> {
    type Ok = ();
    type Error = CanonicalSerError;

    fn serialize_key<T: ?Sized + Serialize>(&mut self, key: &T) -> Result<(), Self::Error> {
        let depth = self.writer.depth;
        let key_start = self.writer.buffers[depth].len();
        key.serialize(MapKeyWriter {
            out: &mut self.writer.buffers[depth],
        })?;
        let key_end = self.writer.buffers[depth].len();
        self.pending_key = Some(key_start..key_end);
        Ok(())
    }

    fn serialize_value<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Self::Error> {
        let key_range = self.pending_key.take().ok_or(CanonicalSerError)?;
        let depth = self.writer.depth;
        let val_start = self.writer.buffers[depth].len();
        value.serialize(&mut *self.writer)?;
        let val_end = self.writer.buffers[depth].len();
        self.writer.entries[depth - 1].push(ObjectEntry {
            key: KeyRef::Buffered(key_range),
            val: val_start..val_end,
        });
        Ok(())
    }

    fn serialize_entry<K: ?Sized + Serialize, V: ?Sized + Serialize>(
        &mut self,
        key: &K,
        value: &V,
    ) -> Result<(), Self::Error> {
        let depth = self.writer.depth;
        let key_start = self.writer.buffers[depth].len();
        key.serialize(MapKeyWriter {
            out: &mut self.writer.buffers[depth],
        })?;
        let key_end = self.writer.buffers[depth].len();
        let val_start = self.writer.buffers[depth].len();
        value.serialize(&mut *self.writer)?;
        let val_end = self.writer.buffers[depth].len();
        self.writer.entries[depth - 1].push(ObjectEntry {
            key: KeyRef::Buffered(key_start..key_end),
            val: val_start..val_end,
        });
        Ok(())
    }

    fn end(self) -> Result<(), Self::Error> {
        self.writer.end_object();
        if self.close_outer_object {
            self.writer.buf().push('}');
        }
        Ok(())
    }
}

/// Writes raw (unescaped) map key strings directly into the current object scratch buffer,
/// matching `serde_json::value::MapKeySerializer`.
struct MapKeyWriter<'a> {
    out: &'a mut String,
}

impl<'a> Serializer for MapKeyWriter<'a> {
    type Ok = ();
    type Error = CanonicalSerError;
    type SerializeSeq = ser::Impossible<(), CanonicalSerError>;
    type SerializeTuple = ser::Impossible<(), CanonicalSerError>;
    type SerializeTupleStruct = ser::Impossible<(), CanonicalSerError>;
    type SerializeTupleVariant = ser::Impossible<(), CanonicalSerError>;
    type SerializeMap = ser::Impossible<(), CanonicalSerError>;
    type SerializeStruct = ser::Impossible<(), CanonicalSerError>;
    type SerializeStructVariant = ser::Impossible<(), CanonicalSerError>;

    fn serialize_bool(self, _v: bool) -> Result<(), Self::Error> {
        Err(CanonicalSerError)
    }

    fn serialize_i8(self, v: i8) -> Result<(), Self::Error> {
        write_i64(self.out, i64::from(v));
        Ok(())
    }

    fn serialize_i16(self, v: i16) -> Result<(), Self::Error> {
        write_i64(self.out, i64::from(v));
        Ok(())
    }

    fn serialize_i32(self, v: i32) -> Result<(), Self::Error> {
        write_i64(self.out, i64::from(v));
        Ok(())
    }

    fn serialize_i64(self, v: i64) -> Result<(), Self::Error> {
        write_i64(self.out, v);
        Ok(())
    }

    fn serialize_i128(self, v: i128) -> Result<(), Self::Error> {
        use fmt::Write as _;
        let _ = write!(self.out, "{v}");
        Ok(())
    }

    fn serialize_u8(self, v: u8) -> Result<(), Self::Error> {
        write_u64(self.out, u64::from(v));
        Ok(())
    }

    fn serialize_u16(self, v: u16) -> Result<(), Self::Error> {
        write_u64(self.out, u64::from(v));
        Ok(())
    }

    fn serialize_u32(self, v: u32) -> Result<(), Self::Error> {
        write_u64(self.out, u64::from(v));
        Ok(())
    }

    fn serialize_u64(self, v: u64) -> Result<(), Self::Error> {
        write_u64(self.out, v);
        Ok(())
    }

    fn serialize_u128(self, v: u128) -> Result<(), Self::Error> {
        use fmt::Write as _;
        let _ = write!(self.out, "{v}");
        Ok(())
    }

    fn serialize_f32(self, _v: f32) -> Result<(), Self::Error> {
        Err(CanonicalSerError)
    }

    fn serialize_f64(self, _v: f64) -> Result<(), Self::Error> {
        Err(CanonicalSerError)
    }

    fn serialize_char(self, v: char) -> Result<(), Self::Error> {
        self.out.push(v);
        Ok(())
    }

    fn serialize_str(self, v: &str) -> Result<(), Self::Error> {
        self.out.push_str(v);
        Ok(())
    }

    fn serialize_bytes(self, _v: &[u8]) -> Result<(), Self::Error> {
        Err(CanonicalSerError)
    }

    fn serialize_none(self) -> Result<(), Self::Error> {
        Err(CanonicalSerError)
    }

    fn serialize_some<T: ?Sized + Serialize>(self, value: &T) -> Result<(), Self::Error> {
        value.serialize(self)
    }

    fn serialize_unit(self) -> Result<(), Self::Error> {
        Err(CanonicalSerError)
    }

    fn serialize_unit_struct(self, _name: &'static str) -> Result<(), Self::Error> {
        Err(CanonicalSerError)
    }

    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
    ) -> Result<(), Self::Error> {
        self.out.push_str(variant);
        Ok(())
    }

    fn serialize_newtype_struct<T: ?Sized + Serialize>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        value.serialize(self)
    }

    fn serialize_newtype_variant<T: ?Sized + Serialize>(
        self,
        _name: &'static str,
        _variant_index: u32,
        _variant: &'static str,
        _value: &T,
    ) -> Result<(), Self::Error> {
        Err(CanonicalSerError)
    }

    fn serialize_seq(self, _len: Option<usize>) -> Result<Self::SerializeSeq, Self::Error> {
        Err(CanonicalSerError)
    }

    fn serialize_tuple(self, _len: usize) -> Result<Self::SerializeTuple, Self::Error> {
        Err(CanonicalSerError)
    }

    fn serialize_tuple_struct(
        self,
        _name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleStruct, Self::Error> {
        Err(CanonicalSerError)
    }

    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleVariant, Self::Error> {
        Err(CanonicalSerError)
    }

    fn serialize_map(self, _len: Option<usize>) -> Result<Self::SerializeMap, Self::Error> {
        Err(CanonicalSerError)
    }

    fn serialize_struct(
        self,
        _name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStruct, Self::Error> {
        Err(CanonicalSerError)
    }

    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStructVariant, Self::Error> {
        Err(CanonicalSerError)
    }
}

impl<'a> Serializer for &'a mut CanonicalWriter {
    type Ok = ();
    type Error = CanonicalSerError;
    type SerializeSeq = SeqWriter<'a>;
    type SerializeTuple = SeqWriter<'a>;
    type SerializeTupleStruct = SeqWriter<'a>;
    type SerializeTupleVariant = SeqWriter<'a>;
    type SerializeMap = ObjectWriter<'a>;
    type SerializeStruct = ObjectWriter<'a>;
    type SerializeStructVariant = ObjectWriter<'a>;

    fn serialize_bool(self, v: bool) -> Result<(), Self::Error> {
        self.buf().push_str(if v { "true" } else { "false" });
        Ok(())
    }

    fn serialize_i8(self, v: i8) -> Result<(), Self::Error> {
        write_i64(self.buf(), i64::from(v));
        Ok(())
    }

    fn serialize_i16(self, v: i16) -> Result<(), Self::Error> {
        write_i64(self.buf(), i64::from(v));
        Ok(())
    }

    fn serialize_i32(self, v: i32) -> Result<(), Self::Error> {
        write_i64(self.buf(), i64::from(v));
        Ok(())
    }

    fn serialize_i64(self, v: i64) -> Result<(), Self::Error> {
        if (-MAX_SAFE_INT..=MAX_SAFE_INT).contains(&v) {
            write_i64(self.buf(), v);
        } else {
            write_js_number(self.buf(), v as f64);
        }
        Ok(())
    }

    fn serialize_i128(self, v: i128) -> Result<(), Self::Error> {
        if let Ok(narrow) = i64::try_from(v) {
            self.serialize_i64(narrow)
        } else if let Ok(narrow) = u64::try_from(v) {
            self.serialize_u64(narrow)
        } else {
            Err(CanonicalSerError)
        }
    }

    fn serialize_u8(self, v: u8) -> Result<(), Self::Error> {
        write_u64(self.buf(), u64::from(v));
        Ok(())
    }

    fn serialize_u16(self, v: u16) -> Result<(), Self::Error> {
        write_u64(self.buf(), u64::from(v));
        Ok(())
    }

    fn serialize_u32(self, v: u32) -> Result<(), Self::Error> {
        write_u64(self.buf(), u64::from(v));
        Ok(())
    }

    fn serialize_u64(self, v: u64) -> Result<(), Self::Error> {
        if v <= MAX_SAFE_UINT {
            write_u64(self.buf(), v);
        } else {
            write_js_number(self.buf(), v as f64);
        }
        Ok(())
    }

    fn serialize_u128(self, v: u128) -> Result<(), Self::Error> {
        if let Ok(narrow) = u64::try_from(v) {
            self.serialize_u64(narrow)
        } else {
            Err(CanonicalSerError)
        }
    }

    fn serialize_f32(self, v: f32) -> Result<(), Self::Error> {
        self.serialize_f64(f64::from(v))
    }

    fn serialize_f64(self, v: f64) -> Result<(), Self::Error> {
        write_js_number(self.buf(), v);
        Ok(())
    }

    fn serialize_char(self, v: char) -> Result<(), Self::Error> {
        let mut buf = [0u8; 4];
        write_string(self.buf(), v.encode_utf8(&mut buf));
        Ok(())
    }

    fn serialize_str(self, v: &str) -> Result<(), Self::Error> {
        write_string(self.buf(), v);
        Ok(())
    }

    fn serialize_bytes(self, v: &[u8]) -> Result<(), Self::Error> {
        let out = self.buf();
        out.push('[');
        for (index, byte) in v.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            write_u64(out, u64::from(*byte));
        }
        out.push(']');
        Ok(())
    }

    fn serialize_none(self) -> Result<(), Self::Error> {
        self.buf().push_str("null");
        Ok(())
    }

    fn serialize_some<T: ?Sized + Serialize>(self, value: &T) -> Result<(), Self::Error> {
        value.serialize(self)
    }

    fn serialize_unit(self) -> Result<(), Self::Error> {
        self.buf().push_str("null");
        Ok(())
    }

    fn serialize_unit_struct(self, _name: &'static str) -> Result<(), Self::Error> {
        self.buf().push_str("null");
        Ok(())
    }

    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
    ) -> Result<(), Self::Error> {
        write_string(self.buf(), variant);
        Ok(())
    }

    fn serialize_newtype_struct<T: ?Sized + Serialize>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        value.serialize(self)
    }

    fn serialize_newtype_variant<T: ?Sized + Serialize>(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        let out = self.buf();
        out.push('{');
        write_string(out, variant);
        out.push(':');
        value.serialize(&mut *self)?;
        self.buf().push('}');
        Ok(())
    }

    fn serialize_seq(self, _len: Option<usize>) -> Result<Self::SerializeSeq, Self::Error> {
        self.buf().push('[');
        Ok(SeqWriter {
            writer: self,
            first: true,
            close_outer_object: false,
        })
    }

    fn serialize_tuple(self, _len: usize) -> Result<Self::SerializeTuple, Self::Error> {
        self.buf().push('[');
        Ok(SeqWriter {
            writer: self,
            first: true,
            close_outer_object: false,
        })
    }

    fn serialize_tuple_struct(
        self,
        _name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleStruct, Self::Error> {
        self.buf().push('[');
        Ok(SeqWriter {
            writer: self,
            first: true,
            close_outer_object: false,
        })
    }

    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleVariant, Self::Error> {
        let out = self.buf();
        out.push('{');
        write_string(out, variant);
        out.push_str(":[");
        Ok(SeqWriter {
            writer: self,
            first: true,
            close_outer_object: true,
        })
    }

    fn serialize_map(self, len: Option<usize>) -> Result<Self::SerializeMap, Self::Error> {
        self.begin_object(len);
        Ok(ObjectWriter {
            writer: self,
            pending_key: None,
            close_outer_object: false,
        })
    }

    fn serialize_struct(
        self,
        _name: &'static str,
        len: usize,
    ) -> Result<Self::SerializeStruct, Self::Error> {
        self.begin_object(Some(len));
        Ok(ObjectWriter {
            writer: self,
            pending_key: None,
            close_outer_object: false,
        })
    }

    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self::SerializeStructVariant, Self::Error> {
        let out = self.buf();
        out.push('{');
        write_string(out, variant);
        out.push(':');
        self.begin_object(Some(len));
        Ok(ObjectWriter {
            writer: self,
            pending_key: None,
            close_outer_object: true,
        })
    }
}

/// Fixed stack buffer implementing `std::io::Write` for zero-allocation `serde_json` number
/// formatting.
struct StackBuf {
    bytes: [u8; 64],
    len: usize,
}

impl StackBuf {
    fn new() -> Self {
        Self {
            bytes: [0; 64],
            len: 0,
        }
    }

    fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..self.len]).unwrap_or("")
    }
}

impl io::Write for StackBuf {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let avail = self.bytes.len().saturating_sub(self.len);
        let n = buf.len().min(avail);
        self.bytes[self.len..self.len + n].copy_from_slice(&buf[..n]);
        self.len += n;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[inline]
fn write_u64(out: &mut String, mut value: u64) {
    if value < 10 {
        out.push((b'0' + value as u8) as char);
        return;
    }
    let mut buf = [0u8; 20];
    let mut pos = buf.len();
    while value > 0 {
        pos -= 1;
        buf[pos] = b'0' + (value % 10) as u8;
        value /= 10;
    }
    out.push_str(std::str::from_utf8(&buf[pos..]).unwrap());
}

#[inline]
fn write_i64(out: &mut String, value: i64) {
    if value < 0 {
        out.push('-');
        write_u64(out, value.unsigned_abs());
    } else {
        write_u64(out, value as u64);
    }
}

/// The value written the way `JSON.stringify` writes it, with every object's keys in byte order.
///
/// CDXC:RemoteMachines 2026-09-21 WHY:
/// `serde_json`'s own `to_string` is NOT `JSON.stringify` and the difference is not cosmetic: it
/// writes an f64 through `ryu`, so a `sidebarOrder` of zero reaches the row as `0.0` where
/// `JSON.stringify` writes `0`. That one character is why the "both writers store the same bytes"
/// claim was false and why every publish rewrote the row instead of being skipped as unchanged (a
/// real stored row of 43,012 characters came back as 43,048, first difference at a `sidebarOrder`).
/// So the text is emitted here rather than by `serde_json`, and numbers follow ECMAScript
/// `Number::toString`, which differs from `ryu` in four places: an integral value has no `.0`,
/// negative zero prints as `0`, the exponent form starts at 1e21 rather than 1e16 and stops at
/// 1e-7 rather than 1e-6.
pub fn json_stringify(value: &Value) -> String {
    let mut out = String::new();
    write_value(&mut out, value);
    out
}

fn write_value(out: &mut String, value: &Value) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(number) => write_number(out, number),
        Value::String(text) => write_string(out, text),
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_value(out, item);
            }
            out.push(']');
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort_by(|left, right| left.as_bytes().cmp(right.as_bytes()));
            out.push('{');
            for (index, key) in keys.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_string(out, key);
                out.push(':');
                write_value(out, &map[key]);
            }
            out.push('}');
        }
    }
}

/// One number, as `JSON.stringify` writes it.
///
/// Every number goes through `f64` on purpose, integers included: the copy this has to match was
/// produced by `JSON.parse` of the daemon's frame followed by `JSON.stringify`, and `JSON.parse`
/// has no integer type. Below 2^53 that changes nothing, because an `i64` of that size is exact as
/// an `f64` and prints as the same digits; above it, printing what JavaScript would print is the
/// point.
fn write_number(out: &mut String, number: &Number) {
    if let Some(i) = number.as_i64() {
        if (-MAX_SAFE_INT..=MAX_SAFE_INT).contains(&i) {
            write_i64(out, i);
            return;
        }
    } else if let Some(u) = number.as_u64() {
        if u <= MAX_SAFE_UINT {
            write_u64(out, u);
            return;
        }
    }
    match number.as_f64() {
        Some(value) => write_js_number(out, value),
        // Unreachable without `serde_json`'s `arbitrary_precision`, which nothing here enables.
        None => {
            use fmt::Write as _;
            let _ = write!(out, "{number}");
        }
    }
}

/// ECMAScript `Number::toString` at radix 10 (ECMA-262, "Number::toString"), which is what
/// `JSON.stringify` emits for a finite number.
///
/// CDXC:RemoteMachines 2026-09-21 WHY:
/// The digits come from `serde_json`'s own formatter (`ryu`) and NOT from Rust's `{}` or `{:e}`,
/// which was the first cut and was wrong 68 times in 400,044 random values: all three emit the
/// shortest digits that round-trip, but where two candidates are exactly equidistant `ryu` and V8
/// both round the last digit to even while Rust's rounds away from zero, so `{:e}` writes
/// `1658206780088562.3` where JavaScript writes `1658206780088562.2`. What this function adds on
/// top of `ryu` is only where ECMAScript puts the decimal point.
pub(crate) fn js_number(value: f64) -> String {
    let mut out = String::new();
    write_js_number(&mut out, value);
    out
}

fn write_js_number(out: &mut String, value: f64) {
    // `JSON.stringify` writes a non-finite number as `null`; `serde_json` cannot hold one in a
    // `Value` at all, so this is the shape of the answer rather than a case that arises.
    if !value.is_finite() {
        out.push_str("null");
        return;
    }
    // Covers negative zero, which ECMAScript prints as `0`.
    if value == 0.0 {
        out.push('0');
        return;
    }
    if value.fract() == 0.0 && (-9_007_199_254_740_992.0..=9_007_199_254_740_992.0).contains(&value)
    {
        write_i64(out, value as i64);
        return;
    }
    let negative = value < 0.0;
    let abs_value = value.abs();
    let mut shortest_buf = StackBuf::new();
    if let Some(number) = Number::from_f64(abs_value) {
        let _ = serde_json::to_writer(&mut shortest_buf, &number);
    } else {
        use io::Write as _;
        let _ = write!(&mut shortest_buf, "{abs_value}");
    }
    let mut digits_buf = [0u8; 32];
    let (digits_len, point) = shortest_parts(shortest_buf.as_str(), &mut digits_buf);
    let digits = std::str::from_utf8(&digits_buf[..digits_len]).unwrap_or("0");
    // The spec's `k` and `n`: the value is `digits` (k of them) read as `0.digits * 10^n`.
    let count = digits_len as i32;
    if negative {
        out.push('-');
    }
    if count <= point && point <= 21 {
        out.push_str(digits);
        for _ in 0..(point - count) {
            out.push('0');
        }
    } else if 0 < point && point <= 21 {
        out.push_str(&digits[..point as usize]);
        out.push('.');
        out.push_str(&digits[point as usize..]);
    } else if -6 < point && point <= 0 {
        out.push_str("0.");
        for _ in 0..(-point) {
            out.push('0');
        }
        out.push_str(digits);
    } else {
        out.push_str(&digits[..1]);
        if count > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push('e');
        out.push(if point > 0 { '+' } else { '-' });
        write_u64(out, (point - 1).unsigned_abs() as u64);
    }
}

/// `serde_json`'s rendering of a positive finite f64 read as the spec's `digits` and `n`, where the
/// value is `0.digits * 10^n`.
///
/// Both of that rendering's forms are handled: `123.45`, which always carries a decimal point, and
/// `1.2345e+21`, whose exponent always carries its sign.
fn shortest_parts(shortest: &str, digits_out: &mut [u8; 32]) -> (usize, i32) {
    let (mantissa, exponent) = match shortest.split_once('e') {
        Some((mantissa, exponent)) => (mantissa, exponent.parse::<i32>().unwrap_or(0)),
        None => (shortest, 0),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let mut len = 0usize;
    for &byte in whole.as_bytes().iter().chain(fraction.as_bytes().iter()) {
        if len < digits_out.len() {
            digits_out[len] = byte;
            len += 1;
        }
    }
    let mut start = 0usize;
    while start < len && digits_out[start] == b'0' {
        start += 1;
    }
    let mut end = len;
    while end > start && digits_out[end - 1] == b'0' {
        end -= 1;
    }
    if start >= end {
        digits_out[0] = b'0';
        return (1, 1);
    }
    let trimmed_len = end - start;
    let trailing = len - end;
    if start > 0 {
        digits_out.copy_within(start..end, 0);
    }
    // `value = int(trimmed) * 10^(trailing + exponent - fraction.len())`, and the spec writes that
    // as `s * 10^(n - k)` with `s = int(trimmed)` and `k = trimmed.len()`.
    let point = trimmed_len as i32 + trailing as i32 + exponent - fraction.len() as i32;
    (trimmed_len, point)
}

/// One string, as `JSON.stringify` writes it.
///
/// CDXC:RemoteMachines 2026-09-21 WHY:
/// The two writers agree here and this spells out why, because "they probably escape the same" is
/// what the number formatting was assumed to be. Both escape exactly `"`, `\` and the C0 controls,
/// both spell the five short escapes the same way and both leave everything else alone, the
/// forward slash and U+2028/U+2029 included (well-formed `JSON.stringify` escapes only LONE
/// SURROGATES, which a Rust `String` cannot hold: a frame carrying one is refused by the parser
/// long before this, which is a different answer from JavaScript's but not a different payload).
fn write_string(out: &mut String, text: &str) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    out.push('"');
    let bytes = text.as_bytes();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        let byte = bytes[i];
        if byte >= 0x20 && byte != b'"' && byte != b'\\' {
            i += 1;
            continue;
        }
        if start < i {
            out.push_str(&text[start..i]);
        }
        match byte {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            0x08 => out.push_str("\\b"),
            0x09 => out.push_str("\\t"),
            0x0a => out.push_str("\\n"),
            0x0c => out.push_str("\\f"),
            0x0d => out.push_str("\\r"),
            _ => {
                let escaped = [
                    b'\\',
                    b'u',
                    b'0',
                    b'0',
                    HEX[(byte >> 4) as usize],
                    HEX[(byte & 0x0f) as usize],
                ];
                out.push_str(std::str::from_utf8(&escaped).unwrap());
            }
        }
        i += 1;
        start = i;
    }
    if start < bytes.len() {
        out.push_str(&text[start..]);
    }
    out.push('"');
}

impl MachinePresentation {
    /// The machine's daemon rows and side state as one snapshot, or `None` while it is not loaded.
    ///
    /// Round-trips: a snapshot fed in through `apply_snapshot` or `seed_last_seen` and asked back
    /// for here serializes to the same bytes, which the `last-seen transition` pass of
    /// `sidebar_replay` asserts against the recording's own snapshot.
    pub fn to_snapshot(&self) -> Option<PresentationSnapshot> {
        let loaded = self.loaded()?;
        let mut sessions: Vec<PresentationSession> = loaded.server_sessions().cloned().collect();
        sessions.sort_by(|left, right| session_order(left).cmp(&session_order(right)));
        Some(PresentationSnapshot {
            revision: loaded.revision,
            generated_at: loaded.generated_at.clone(),
            projects: loaded.projects().to_vec().into(),
            groups: loaded.groups().to_vec().into(),
            sessions: sessions.into(),
            capabilities: loaded.capabilities.clone(),
            auto_settle_after_days: loaded.auto_settle_after_days.clone(),
            workspace_groups: self.side_state().workspace_groups.clone(),
            sidebar_project_collections: self.side_state().project_collections.clone(),
            sidebar_spaces: self.side_state().spaces.clone(),
            sidebar_spaces_enabled: self.side_state().spaces_enabled,
            sidebar_workspaces: self.side_state().workspaces.clone(),
            custom_session_tags: self.side_state().custom_session_tags.clone(),
            extension_panels: self.side_state().extension_panels.clone(),
            chat_extensions: self.side_state().chat_extensions.clone(),
            icons_by_ref: None,
        })
    }

    /// The same snapshot for the copy kept on disk, with each project icon in it once.
    ///
    /// CDXC:StateSync 2026-12-26 WHY:
    /// Worktrees share their repository's icon, so a computer with 565 of them stored the same 8
    /// pictures 565 times: 5.5 of 7 MB. Its copy passed the 8 MiB bound, was refused from then
    /// on, and an offline computer showed a list days old. `from_snapshot` puts them back.
    pub fn to_storage_snapshot(&self) -> Option<PresentationSnapshot> {
        let mut snapshot = self.to_snapshot()?;
        let mut refs: HashMap<String, String> = HashMap::new();
        for project in &mut snapshot.projects.rows {
            let Some(icon) = project.discovered_icon_data_url.take() else {
                continue;
            };
            let next = refs.len();
            let icon_ref = refs.entry(icon).or_insert_with(|| format!("icon-{next}"));
            project.discovered_icon_ref = Some(icon_ref.clone());
        }
        if !refs.is_empty() {
            let icons = refs.into_iter().map(|(icon, icon_ref)| (icon_ref, icon));
            snapshot.icons_by_ref = Some(icons.collect());
        }
        Some(snapshot)
    }
}

/// `orderPresentationSessions`' key sequence.
fn session_order(session: &PresentationSession) -> (&str, &str, &str, &str) {
    (
        session.project_id.as_str(),
        session.group_id.as_str(),
        session.sort_key.as_str(),
        session.session_id.as_str(),
    )
}
