package expo.modules.ghostexnative

import android.content.Context
import android.util.Base64
import java.io.File
import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.Signature
import java.security.spec.ECGenParameterSpec
import java.security.spec.PKCS8EncodedKeySpec

/** In place of the app's GhostexDeviceKey: a P-256 key in a file, because a JVM has no Android Keystore. */
object GhostexDeviceKey {
  private var made = false

  fun exists(): Boolean = made

  @Synchronized
  fun publicKey(context: Context): String {
    val file = File(context.noBackupFilesDir, "device-key")
    if (!file.exists()) {
      val pair = KeyPairGenerator.getInstance("EC").apply { initialize(ECGenParameterSpec("secp256r1")) }.generateKeyPair()
      val point = pair.public.encoded.let { it.copyOfRange(it.size - 65, it.size) }
      file.writeText(Base64.encodeToString(pair.private.encoded, Base64.NO_WRAP) + "\n" + Base64.encodeToString(point, Base64.NO_WRAP))
    }
    made = true
    return file.readLines()[1]
  }

  @Synchronized
  fun sign(context: Context, payload: String): String {
    publicKey(context)
    val encoded = Base64.decode(File(context.noBackupFilesDir, "device-key").readLines()[0], Base64.NO_WRAP)
    val key = KeyFactory.getInstance("EC").generatePrivate(PKCS8EncodedKeySpec(encoded))
    return Base64.encodeToString(Signature.getInstance("SHA256withECDSA").apply {
      initSign(key)
      update(payload.toByteArray())
    }.sign(), Base64.NO_WRAP)
  }
}
