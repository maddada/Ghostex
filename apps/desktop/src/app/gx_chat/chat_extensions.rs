//! What each open chat is told about chat extensions (`Event::ChatExtensionsChanged`): the
//! `chatExtensions` of its own machine's presentation and that machine's gxserver origin, which the
//! slot pages load from (packages/gx-chat-core/src/extras/chat_extensions.rs).
//!
//! The app publishes every machine's map whenever its sidebar list updates (`gx_store`, the desktop
//! and the web build alike); the chat host hands every chat whose copy is older, or whose machine's
//! origin moved, its own machine's map (`world.rs`).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use ghostex_gx_chat_core::protocol::chat_extension::ChatExtensions;
use ghostex_gx_core::{MachineId, PresentationStore};

#[derive(Default)]
struct Published {
    revision: u64,
    /// By the chat host's machine key (`"local"`, or a remote machine's settings id).
    extensions: Arc<BTreeMap<String, ChatExtensions>>,
}

static PUBLISHED: Mutex<Option<Published>> = Mutex::new(None);

/// Reads every machine's `chatExtensions` from the store and publishes them when they moved.
pub(crate) fn publish(store: &PresentationStore) {
    let mut published = PUBLISHED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let published = published.get_or_insert_with(Default::default);
    let mut matched = 0usize;
    let mut unchanged = true;
    for (machine, presentation) in store.machines() {
        let Some(map) = presentation.side_state().chat_extensions.as_ref() else {
            continue;
        };
        let key = match machine {
            MachineId::Local => super::LOCAL_MACHINE_ID,
            MachineId::Remote(id) => id.as_str(),
        };
        if published.extensions.get(key) == Some(map) {
            matched += 1;
        } else {
            unchanged = false;
            break;
        }
    }
    if unchanged && matched == published.extensions.len() {
        return;
    }
    let extensions: BTreeMap<String, ChatExtensions> = store
        .machines()
        .filter_map(|(machine, presentation)| {
            let map = presentation.side_state().chat_extensions.clone()?;
            let key = match machine {
                MachineId::Local => super::LOCAL_MACHINE_ID.to_string(),
                MachineId::Remote(id) => id.clone(),
            };
            Some((key, map))
        })
        .collect();
    published.revision += 1;
    published.extensions = Arc::new(extensions);
    #[cfg(not(ghostex_web))]
    super::worker::nudge_computers();
}

/// The published revision (0 before anything was published) and every machine's map.
pub(super) fn current() -> (u64, Arc<BTreeMap<String, ChatExtensions>>) {
    PUBLISHED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .map(|published| (published.revision, published.extensions.clone()))
        .unwrap_or_default()
}
