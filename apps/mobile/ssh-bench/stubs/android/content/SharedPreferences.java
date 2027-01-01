package android.content;

public interface SharedPreferences {
  String getString(String key, String missing);
  Editor edit();

  interface Editor {
    Editor putString(String key, String value);
    Editor remove(String key);
    void apply();
  }
}
