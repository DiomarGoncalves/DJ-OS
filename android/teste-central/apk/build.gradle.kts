plugins { id("com.android.application") version "8.10.1" }

android {
    namespace = "com.djos.testecentral"
    compileSdk = 35
    defaultConfig {
        applicationId = "com.djos.testecentral"
        minSdk = 28
        targetSdk = 29 // a central usa sdcardfs: só o modo legado lê o pendrive
        versionCode = 1
        versionName = "0.1"
        ndk { abiFilters += "armeabi-v7a" } // o Android da central é 32 bits
    }
    buildTypes { release { isMinifyEnabled = false; signingConfig = signingConfigs.getByName("debug") } }
    packaging { jniLibs { useLegacyPackaging = true } }
    lint { checkReleaseBuilds = false; abortOnError = false }
}
