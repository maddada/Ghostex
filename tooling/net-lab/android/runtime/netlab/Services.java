package netlab;

import android.net.ConnectivityManager;

/** What `Context.getSystemService(Class)` answers; the lab's phone has a network and nothing else. */
public final class Services {
  public static Object of(Class<?> type) { return type == ConnectivityManager.class ? ConnectivityManager.lab() : null; }
}
