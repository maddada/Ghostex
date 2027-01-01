package expo.modules.ghostexnative

import android.content.Context

internal const val VERSION = "after "

internal fun newConnection(id: String, config: SshConfigRecord) =
  GhostexSshConnection(Context(), id, config, { _, _, _ -> }) { _, _ -> }

internal fun openWithSignIn(config: SshConfigRecord, port: Int) {
  config.openForwards = listOf(OpenForwardRecord().also {
    it.port = port
    it.host = "127.0.0.1"
  })
}
