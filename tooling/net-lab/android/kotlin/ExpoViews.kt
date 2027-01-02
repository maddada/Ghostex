package expo.modules.kotlin.views

import android.content.Context
import android.widget.LinearLayout
import expo.modules.kotlin.AppContext

abstract class ExpoView(context: Context, val appContext: AppContext) : LinearLayout(context) {
  open val shouldUseAndroidLayout: Boolean = false
}
