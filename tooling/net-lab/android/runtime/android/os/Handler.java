package android.os;

import java.util.*;
import java.util.concurrent.*;

public class Handler {
  public interface Callback { boolean handleMessage(Message message); }

  private final Looper looper;
  private final Map<Runnable, List<Future<?>>> waiting = new IdentityHashMap<>();

  public Handler() { this(Looper.myLooper()); }
  public Handler(Callback callback) { this(Looper.myLooper()); }
  public Handler(Looper looper) { this.looper = looper; }
  public Handler(Looper looper, Callback callback) { this(looper); }

  public final Looper getLooper() { return looper; }
  public final boolean post(Runnable work) { return postDelayed(work, 0); }
  public final boolean postAtFrontOfQueue(Runnable work) { return postDelayed(work, 0); }
  public final boolean postAtTime(Runnable work, long uptime) { return postDelayed(work, uptime - SystemClock.uptimeMillis()); }

  public final boolean postDelayed(Runnable work, long delay) {
    synchronized (waiting) {
      List<Future<?>> list = waiting.computeIfAbsent(work, key -> new ArrayList<>());
      Future<?>[] own = new Future<?>[1];
      own[0] = looper.queue.schedule(() -> {
        synchronized (waiting) {
          list.remove(own[0]);
          if (list.isEmpty()) waiting.remove(work);
        }
        try { work.run(); } catch (Throwable error) { error.printStackTrace(); }
      }, Math.max(0, delay), TimeUnit.MILLISECONDS);
      list.add(own[0]);
    }
    return true;
  }

  public final void removeCallbacks(Runnable work) {
    synchronized (waiting) {
      List<Future<?>> list = waiting.remove(work);
      if (list != null) for (Future<?> one : list) one.cancel(false);
    }
  }

  public final boolean hasCallbacks(Runnable work) { synchronized (waiting) { return waiting.containsKey(work); } }

  public final void removeCallbacksAndMessages(Object token) {
    synchronized (waiting) {
      for (List<Future<?>> list : waiting.values()) for (Future<?> one : list) one.cancel(false);
      waiting.clear();
    }
  }

  public void handleMessage(Message message) { }
  public void dispatchMessage(Message message) { handleMessage(message); }
  public final Message obtainMessage() { return new Message(); }
  public final Message obtainMessage(int what) { Message message = new Message(); message.what = what; return message; }
  public final Message obtainMessage(int what, Object object) { Message message = obtainMessage(what); message.obj = object; return message; }
  public final boolean sendMessage(Message message) { return post(() -> dispatchMessage(message)); }
  public final boolean sendEmptyMessage(int what) { return sendMessage(obtainMessage(what)); }
}
