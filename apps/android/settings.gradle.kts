rootProject.name = "skipper-android"

include(":core")
// The app needs Google's repository and the Android SDK. The rest is tested without them.
if (!providers.gradleProperty("coreOnly").isPresent) include(":app")
