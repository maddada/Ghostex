package android.net;

import android.os.Handler;
import android.os.Looper;
import java.util.*;

/** Which networks the lab's phone has. A new listener hears every network that is up, as on Android. */
public class ConnectivityManager {
  public static class NetworkCallback {
    public static final int FLAG_NONE = 0, FLAG_INCLUDE_LOCATION_INFO = 1;
    public NetworkCallback() { }
    public NetworkCallback(int flags) { }
    public void onAvailable(Network network) { }
    public void onLosing(Network network, int maxMsToLive) { }
    public void onLost(Network network) { }
    public void onUnavailable() { }
    public void onCapabilitiesChanged(Network network, NetworkCapabilities capabilities) { }
    public void onLinkPropertiesChanged(Network network, LinkProperties properties) { }
    public void onBlockedStatusChanged(Network network, boolean blocked) { }
  }

  private static final class Listener {
    final NetworkRequest request;
    final Handler handler;
    Network told;
    Listener(NetworkRequest request, Handler handler) { this.request = request; this.handler = handler; }
  }

  private static final ConnectivityManager LAB = new ConnectivityManager();
  private final List<Network> up = new ArrayList<>();
  private final Map<NetworkCallback, Listener> listeners = new LinkedHashMap<>();

  public static ConnectivityManager lab() { return LAB; }

  public synchronized void labUp(Network network) {
    if (!up.contains(network)) up.add(0, network);
    tell(network, true);
  }

  public synchronized void labDown(Network network) {
    up.remove(network);
    tell(network, false);
  }

  private void tell(Network network, boolean available) {
    for (Map.Entry<NetworkCallback, Listener> entry : listeners.entrySet()) {
      Listener listener = entry.getValue();
      if (listener.request == null) tellDefault(entry.getKey(), listener);
      else if (listener.request.matches(network)) call(entry.getKey(), listener, network, available);
    }
  }

  private void tellDefault(NetworkCallback callback, Listener listener) {
    Network active = getActiveNetwork();
    if (Objects.equals(active, listener.told)) return;
    if (active == null) call(callback, listener, listener.told, false);
    else call(callback, listener, active, true);
    listener.told = active;
  }

  private static void call(NetworkCallback callback, Listener listener, Network network, boolean available) {
    listener.handler.post(() -> {
      if (!available) { callback.onLost(network); return; }
      callback.onAvailable(network);
      callback.onCapabilitiesChanged(network, new NetworkCapabilities(network.labTransport()));
      callback.onLinkPropertiesChanged(network, network.labLinkProperties());
    });
  }

  private synchronized void add(NetworkRequest request, NetworkCallback callback, Handler handler) {
    Listener listener = new Listener(request, handler);
    listeners.put(callback, listener);
    if (request == null) { tellDefault(callback, listener); return; }
    for (Network network : up) if (request.matches(network)) call(callback, listener, network, true);
  }

  public void registerNetworkCallback(NetworkRequest request, NetworkCallback callback) { add(request, callback, new Handler(Looper.getMainLooper())); }
  public void registerNetworkCallback(NetworkRequest request, NetworkCallback callback, Handler handler) { add(request, callback, handler); }
  public void registerDefaultNetworkCallback(NetworkCallback callback) { add(null, callback, new Handler(Looper.getMainLooper())); }
  public void registerDefaultNetworkCallback(NetworkCallback callback, Handler handler) { add(null, callback, handler); }
  public synchronized void unregisterNetworkCallback(NetworkCallback callback) { listeners.remove(callback); }

  /** The app's own default network: Wi-Fi before mobile data. A VPN is a listener's business here, not the default. */
  public synchronized Network getActiveNetwork() {
    Network cellular = null;
    for (Network network : up) {
      if (network.labTransport().equals("wifi")) return network;
      if (network.labTransport().equals("cellular")) cellular = network;
    }
    return cellular;
  }

  public synchronized Network[] getAllNetworks() { return up.toArray(new Network[0]); }
  public NetworkCapabilities getNetworkCapabilities(Network network) { return network == null ? null : new NetworkCapabilities(network.labTransport()); }
}
