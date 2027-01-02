package android.os;

import java.util.concurrent.*;

/** One thread that runs what is posted to it, in order. */
public final class Looper {
  private static final Looper MAIN = new Looper("main-looper");
  private static final ThreadLocal<Looper> CURRENT = new ThreadLocal<>();
  final ScheduledThreadPoolExecutor queue;
  private volatile Thread thread;

  Looper(String name) {
    queue = new ScheduledThreadPoolExecutor(1, work -> {
      thread = new Thread(() -> { CURRENT.set(this); work.run(); }, name);
      thread.setDaemon(true);
      return thread;
    });
    queue.setRemoveOnCancelPolicy(true);
    queue.setExecuteExistingDelayedTasksAfterShutdownPolicy(false);
  }

  public static Looper getMainLooper() { return MAIN; }
  public static Looper myLooper() { Looper own = CURRENT.get(); return own == null ? MAIN : own; }
  public static void prepare() { }
  public static void loop() { }
  public Thread getThread() { return thread == null ? Thread.currentThread() : thread; }
  public boolean isCurrentThread() { return Thread.currentThread() == thread; }
  public void quit() { queue.shutdownNow(); }
  public void quitSafely() { queue.shutdown(); }
}
