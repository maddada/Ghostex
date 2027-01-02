package expo.modules.core.interfaces

import android.app.Application
import android.content.Context

interface ApplicationLifecycleListener {
  fun onCreate(application: Application) = Unit
}

interface Package {
  fun createApplicationLifecycleListeners(context: Context): List<ApplicationLifecycleListener> = emptyList()
}
