package expo.modules.ghostexnative

import android.content.Context

internal const val VERSION = "15.1"

internal fun newConnection(id: String, config: SshConfigRecord) = GhostexSshConnection(Context(), id, config) { _, _ -> }

internal fun openWithSignIn(config: SshConfigRecord, port: Int) = Unit
