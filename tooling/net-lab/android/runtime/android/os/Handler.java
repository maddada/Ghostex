package android.os;

import java.util.*;
import java.util.concurrent.*;

public class Handler {
  public interface Callback { boolean handleMessage(Message message); }

  private final Looper looper;
  private static final class Waiting {
    final Object token;
    Future<?> turn;
    Waiting(Object token) { this.token = token; }
  }
  private final Map<Runnable, List<Waiting>> waiting = new IdentityHashMap<>();

  public Handler() { this(Looper.myLooper()); }
  public Handler(Callback callback) { this(Looper.myLooper()); }
  public Handler(Looper looper) { this.looper = looper; }
  public Handler(Looper looper, Callback callback) { this(looper); }

  public final Looper getLooper() { return looper; }
  public final boolean post(Runnable work) { return postDelayed(work, 0); }
  public final boolean postAtFrontOfQueue(Runnable work) { return postDelayed(work, 0); }
  public final boolean postAtTime(Runnable work, long uptime) { return postAtTime(work, null, uptime); }
  public final boolean postAtTime(Runnable work, Object token, long uptime) { return postDelayed(work, token, uptime - SystemClock.uptimeMillis()); }
  public final boolean postDelayed(Runnable work, long delay) { return postDelayed(work, null, delay); }

  public final boolean postDelayed(Runnable work, Object token, long delay) {
    synchronized (waiting) {
      List<Waiting> list = waiting.computeIfAbsent(work, key -> new ArrayList<>());
      Waiting own = new Waiting(token);
      own.turn = looper.queue.schedule(() -> {
        synchronized (waiting) {
          list.remove(own);
          if (list.isEmpty()) waiting.remove(work);
        }
        try { work.run(); } catch (Throwable error) { error.printStackTrace(); }
      }, Math.max(0, delay), TimeUnit.MILLISECONDS);
      list.add(own);
    }
    return true;
  }

  public final void removeCallbacks(Runnable work) { remove(work, null); }
  public final void removeCallbacks(Runnable work, Object token) { remove(work, token); }
  public final void removeCallbacksAndMessages(Object token) { remove(null, token); }

  /** No work or no token means any. */
  private void remove(Runnable work, Object token) {
    synchronized (waiting) {
      waiting.entrySet().removeIf((entry) -> {
        if (work != null && entry.getKey() != work) return false;
        entry.getValue().removeIf((one) -> (token == null || one.token == token) && (one.turn.cancel(false) || true));
        return entry.getValue().isEmpty();
      });
    }
  }

  public final boolean hasCallbacks(Runnable work) { synchronized (waiting) { return waiting.containsKey(work); } }

  public void handleMessage(Message message) { }
  public void dispatchMessage(Message message) { handleMessage(message); }
  public final Message obtainMessage() { return new Message(); }
  public final Message obtainMessage(int what) { Message message = new Message(); message.what = what; return message; }
  public final Message obtainMessage(int what, Object object) { Message message = obtainMessage(what); message.obj = object; return message; }
  public final boolean sendMessage(Message message) { return post(() -> dispatchMessage(message)); }
  public final boolean sendEmptyMessage(int what) { return sendMessage(obtainMessage(what)); }
}
