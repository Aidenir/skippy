// All plugins are loaded here, so that they can see each other.
buildscript {
    repositories {
        google {
            // Everything else is on Maven Central.
            content {
                includeGroupByRegex("androidx.*")
                includeGroupByRegex("com\\.android.*")
                includeGroupByRegex("com\\.google\\.(android|testing|mlkit).*")
            }
        }
        mavenCentral()
        gradlePluginPortal()
    }
    dependencies {
        classpath("org.jetbrains.kotlin:kotlin-gradle-plugin:2.4.21")
        classpath("org.jetbrains.kotlin:kotlin-serialization:2.4.21")
        if (!providers.gradleProperty("coreOnly").isPresent) {
            classpath("com.android.tools.build:gradle:9.5.3")
            classpath("org.jetbrains.kotlin:compose-compiler-gradle-plugin:2.4.21")
        }
    }
}

subprojects {
    repositories {
        google {
            // Everything else is on Maven Central.
            content {
                includeGroupByRegex("androidx.*")
                includeGroupByRegex("com\\.android.*")
                includeGroupByRegex("com\\.google\\.(android|testing|mlkit).*")
            }
        }
        mavenCentral()
    }
}
