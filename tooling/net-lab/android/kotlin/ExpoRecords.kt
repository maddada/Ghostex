package expo.modules.kotlin.records

interface Record

@Target(AnnotationTarget.PROPERTY)
@Retention(AnnotationRetention.RUNTIME)
annotation class Field(val key: String = "")
