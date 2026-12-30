package android.os;

public class HandlerThread extends Thread {
  private final Looper looper;
  public HandlerThread(String name) { this(name, 0); }
  public HandlerThread(String name, int priority) { super(name); setDaemon(true); looper = new Looper(name); }
  public Looper getLooper() { return looper; }
  public boolean quit() { looper.quit(); return true; }
  public boolean quitSafely() { looper.quitSafely(); return true; }
}
