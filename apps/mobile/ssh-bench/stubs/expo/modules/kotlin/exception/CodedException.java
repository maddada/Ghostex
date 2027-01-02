package expo.modules.kotlin.exception;

public class CodedException extends Exception {
  public CodedException(String code, String message, Throwable cause) { super(message, cause); }
}
