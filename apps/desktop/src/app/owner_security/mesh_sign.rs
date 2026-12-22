//! Signing the mesh's member list with this computer's owner key.
//!
//! CDXC:RemotePairing 2026-12-22 WHY:
//! The key signs only text that starts with the mesh's own words, added here, so nothing gxserver
//! hands the app can be turned into an approval or a sign-in. What the text says is checked
//! against the user's click before it gets here (native_sidebar/device_checks/mesh.rs).
//! SEE-ALSO: `ROSTER_DOMAIN` and `REMOVAL_DOMAIN` in packages/pair-route/src/mesh.rs.
use super::{Transport, owner_key_for};
use serde_json::{Value, json};

#[derive(Clone, Copy)]
pub(crate) enum MeshText {
    List,
    Removal,
}

/// The public half, as gxserver lists it. Reads the OS key store: never on the main thread.
pub(crate) fn mesh_signer() -> Result<String, String> {
    Ok(owner_key_for(&Transport::Local)?.public_key_b64())
}

pub(crate) fn sign_mesh_text(kind: MeshText, body: &str) -> Result<Value, String> {
    let domain = match kind {
        MeshText::List => "ghostex-mesh-list-v1\n",
        MeshText::Removal => "ghostex-mesh-removal-v1\n",
    };
    let key = owner_key_for(&Transport::Local)?;
    let signature = key
        .sign_b64(format!("{domain}{body}").as_bytes())
        .map_err(|error| error.to_string())?;
    Ok(json!({"body":body, "signer":key.public_key_b64(), "signature":signature}))
}
