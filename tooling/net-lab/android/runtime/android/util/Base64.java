package android.util;

public final class Base64 {
  public static final int DEFAULT = 0, NO_PADDING = 1, NO_WRAP = 2, CRLF = 4, URL_SAFE = 8;

  public static String encodeToString(byte[] input, int flags) {
    java.util.Base64.Encoder encoder = (flags & URL_SAFE) != 0 ? java.util.Base64.getUrlEncoder()
      : (flags & NO_WRAP) != 0 ? java.util.Base64.getEncoder() : java.util.Base64.getMimeEncoder(76, new byte[] {'\n'});
    return ((flags & NO_PADDING) != 0 ? encoder.withoutPadding() : encoder).encodeToString(input);
  }

  public static byte[] encode(byte[] input, int flags) {
    return encodeToString(input, flags).getBytes(java.nio.charset.StandardCharsets.US_ASCII);
  }

  public static byte[] decode(String text, int flags) {
    return (flags & URL_SAFE) != 0 ? java.util.Base64.getUrlDecoder().decode(text.trim()) : java.util.Base64.getMimeDecoder().decode(text);
  }
}
