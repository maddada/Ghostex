package android.content;

import java.util.concurrent.ConcurrentHashMap;

public class Context {
  public static final int MODE_PRIVATE = 0;
  private static final ConcurrentHashMap<String, String> KEPT = new ConcurrentHashMap<>();

  public Context getApplicationContext() { return this; }

  public SharedPreferences getSharedPreferences(String name, int mode) {
    return new SharedPreferences() {
      @Override public String getString(String key, String missing) { return KEPT.getOrDefault(key, missing); }
      @Override public Editor edit() {
        return new Editor() {
          @Override public Editor putString(String key, String value) { KEPT.put(key, value); return this; }
          @Override public Editor remove(String key) { KEPT.remove(key); return this; }
          @Override public void apply() {}
        };
      }
    };
  }
}
