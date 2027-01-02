package expo.modules.kotlin.exception

open class CodedException(private val codeOrNull: String?, message: String?, cause: Throwable?) : Exception(message, cause) {
  constructor(message: String) : this(null, message, null)
  constructor(message: String, cause: Throwable?) : this(null, message, cause)

  val code: String get() = codeOrNull ?: "ERR_" + javaClass.simpleName.uppercase()
}
