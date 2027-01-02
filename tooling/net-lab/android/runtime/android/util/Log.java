package android.util;

public final class Log {
  private static int line(char level, String tag, String message, Throwable error) {
    System.err.println(System.currentTimeMillis() + " " + level + "/" + tag + ": " + message + (error == null ? "" : " " + error));
    return 0;
  }
  public static int v(String tag, String message) { return line('V', tag, message, null); }
  public static int d(String tag, String message) { return line('D', tag, message, null); }
  public static int i(String tag, String message) { return line('I', tag, message, null); }
  public static int w(String tag, String message) { return line('W', tag, message, null); }
  public static int e(String tag, String message) { return line('E', tag, message, null); }
  public static int v(String tag, String message, Throwable error) { return line('V', tag, message, error); }
  public static int d(String tag, String message, Throwable error) { return line('D', tag, message, error); }
  public static int i(String tag, String message, Throwable error) { return line('I', tag, message, error); }
  public static int w(String tag, String message, Throwable error) { return line('W', tag, message, error); }
  public static int w(String tag, Throwable error) { return line('W', tag, "", error); }
  public static int e(String tag, String message, Throwable error) { return line('E', tag, message, error); }
  public static boolean isLoggable(String tag, int level) { return true; }
  public static String getStackTraceString(Throwable error) { return String.valueOf(error); }
}
