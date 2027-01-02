package android.util;

public class Log {
  private static final boolean SHOWN = System.getenv("SSH_BENCH_LOG") != null;
  private static int show(String tag, String text) {
    if (SHOWN) System.err.println(tag + ": " + text);
    return 0;
  }
  public static int i(String tag, String text) { return show(tag, text); }
  public static int w(String tag, String text) { return show(tag, text); }
  public static int w(String tag, String text, Throwable error) { return show(tag, text + " " + error); }
}
