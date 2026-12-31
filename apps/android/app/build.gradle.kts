plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
    id("org.jetbrains.kotlin.plugin.serialization")
}

/** The app has the version of everything else in the repository. */
val release = Regex("^version = \"(\\d+)\\.(\\d+)\\.(\\d+)\"", RegexOption.MULTILINE)
    .find(rootProject.file("../../Cargo.toml").readText())!!.groupValues.drop(1).map(String::toInt)

android {
    namespace = "skipper.app"
    compileSdk {
        version = release(37) { minorApiLevel = 1 }
    }

    defaultConfig {
        applicationId = "io.github.aidenir.skipper"
        minSdk = 31
        targetSdk = 36
        versionCode = release[0] * 1_000_000 + release[1] * 1_000 + release[2]
        versionName = release.joinToString(".")
    }

    buildTypes {
        debug {
            // Can be installed beside a released one.
            applicationIdSuffix = ".debug"
        }
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"))
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures { compose = true }

    lint {
        warningsAsErrors = true
        // New versions of others' code should not fail the check of a change here.
        disable += setOf("GradleDependency", "NewerVersionAvailable", "AndroidGradlePluginVersion", "OldTargetApi")
    }

    testOptions { unitTests.isIncludeAndroidResources = true }
}

kotlin {
    compilerOptions {
        jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
        allWarningsAsErrors.set(true)
    }
}

dependencies {
    implementation(project(":core"))
    implementation(platform("androidx.compose:compose-bom:2026.12.00"))
    implementation("androidx.compose.material3:material3")
    implementation("androidx.activity:activity-compose:1.13.1")
    implementation("androidx.core:core-ktx:1.20.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")
    // Draws terminals. The emulator is libvterm, which is also in Neovim.
    implementation("org.connectbot:termlib:0.6.0")
    // Reads the pairing code with the camera, without anything from Google on the phone.
    implementation("com.journeyapps:zxing-android-embedded:4.3.0")

    testImplementation(kotlin("test-junit"))
    testImplementation("org.robolectric:robolectric:4.18.1")
    testImplementation("androidx.compose.ui:ui-test-junit4")
    debugImplementation("androidx.compose.ui:ui-test-manifest")
}

tasks.withType<Test>().configureEach {
    // Real drawing, for the pictures of the screens.
    systemProperty("robolectric.graphicsMode", "NATIVE")
    systemProperty("screenshots", layout.buildDirectory.dir("screenshots").get().asFile.path)
    outputs.dir(layout.buildDirectory.dir("screenshots"))
    testLogging {
        events("failed")
        exceptionFormat = org.gradle.api.tasks.testing.logging.TestExceptionFormat.FULL
    }
}
