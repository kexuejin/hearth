plugins {
    kotlin("multiplatform") version "2.4.0"
    kotlin("plugin.serialization") version "2.4.0"
    id("com.android.kotlin.multiplatform.library") version "9.4.1"
    `maven-publish`
}

group = "io.github.kexuejin"
version = "0.1.0"

repositories {
    mavenCentral()
    google()
}

fun nativeRoot(propertyName: String): String {
    (findProperty(propertyName) as String?)?.let { return it }
    System.getenv("HEARTH_TARGET_DIR")?.let { return it }
    System.getenv("CARGO_TARGET_DIR")?.let { return it }
    val repoRoot = projectDir.parentFile.parentFile
    val cargoBin = listOf(
        File(System.getProperty("user.home"), ".cargo/bin/cargo").absolutePath,
        "/opt/homebrew/bin/cargo",
        "cargo",
    ).firstOrNull { it == "cargo" || File(it).canExecute() } ?: "cargo"
    val fromCargo = runCatching {
        val proc = ProcessBuilder(cargoBin, "metadata", "--format-version", "1", "--no-deps")
            .directory(repoRoot)
            .redirectErrorStream(false)
            .start()
        val out = proc.inputStream.bufferedReader().readText()
        if (proc.waitFor() != 0) null
        else Regex("\"target_directory\":\"([^\"]+)\"").find(out)?.groupValues?.get(1)
    }.getOrNull()
    if (fromCargo != null) return fromCargo
    val cargoConfig = File(System.getProperty("user.home"), ".cargo/config.toml")
    if (cargoConfig.isFile) {
        val fromConfig = Regex("""target-dir\s*=\s*"([^"]+)"""")
            .find(cargoConfig.readText())
            ?.groupValues
            ?.get(1)
        if (!fromConfig.isNullOrBlank()) return fromConfig
    }
    return File(repoRoot, "target").canonicalFile.absolutePath
}

kotlin {
    androidLibrary {
        namespace = "io.github.kexuejin.hearth"
        compileSdk = 36
        // minSdk 24 matches Tenon (24) and remains compatible with Yuji (26).
        minSdk = 24
    }

    jvm()

    val iosNativeRoot = nativeRoot("iosNativeRoot")
    val uniffiKmpSrc = File(projectDir, "src/uniffiKmp")
    val hasGeneratedNative = File(uniffiKmpSrc, "nativeInterop/hearth_uniffi.def").isFile

    listOf(iosArm64(), iosSimulatorArm64()).forEach { target ->
        val triple = if (target.name.contains("Simulator", ignoreCase = true)) {
            "aarch64-apple-ios-sim"
        } else {
            "aarch64-apple-ios"
        }
        val libDir = File(iosNativeRoot, "$triple/release")
        if (hasGeneratedNative) {
            target.compilations.getByName("main").defaultSourceSet.kotlin
                .srcDir(File(uniffiKmpSrc, "nativeMain/kotlin"))
            target.compilations.getByName("main").cinterops.create("hearth_uniffi") {
                defFile(File(uniffiKmpSrc, "nativeInterop/hearth_uniffi.def"))
                includeDirs(File(uniffiKmpSrc, "nativeInterop/cinterop/headers/hearth_uniffi"))
                extraOpts("-libraryPath", libDir.absolutePath)
            }
            target.compilations.getByName("test").compilerOptions.configure {
                freeCompilerArgs.addAll(
                    "-linker-option", "-L${libDir.absolutePath}",
                    "-linker-option", "-lhearth_uniffi",
                )
            }
        }
    }

    sourceSets {
        val commonMain by getting {
            if (File(uniffiKmpSrc, "commonMain/kotlin").isDirectory) {
                kotlin.srcDir(File(uniffiKmpSrc, "commonMain/kotlin"))
            }
            // Intentionally NO ktor / NO sqldelight here so Yuji stays lightweight;
            // hosts inject HttpStreamPort and SessionStorePort.
            dependencies {
                implementation("org.jetbrains.kotlinx:atomicfu:0.26.1")
                implementation("org.jetbrains.kotlinx:kotlinx-coroutines-core:1.10.2")
                implementation("org.jetbrains.kotlinx:kotlinx-serialization-json:1.9.0")
            }
        }
        val androidMain by getting {
            if (File(uniffiKmpSrc, "androidMain/kotlin").isDirectory) {
                kotlin.srcDir(File(uniffiKmpSrc, "androidMain/kotlin"))
            }
            dependencies {
                implementation("net.java.dev.jna:jna:5.14.0@aar")
                implementation("androidx.annotation:annotation:1.9.1")
            }
        }
        val jvmMain by getting {
            if (File(uniffiKmpSrc, "jvmMain/kotlin").isDirectory) {
                kotlin.srcDir(File(uniffiKmpSrc, "jvmMain/kotlin"))
            }
            dependencies {
                implementation("net.java.dev.jna:jna:5.14.0")
            }
        }
        val jvmTest by getting {
            dependencies {
                implementation(kotlin("test"))
                implementation("org.jetbrains.kotlinx:kotlinx-coroutines-test:1.10.2")
            }
        }
    }
}

tasks.withType<Test>().configureEach {
    val candidates = listOf(
        File(projectDir, "build/native/host"),
        File(nativeRoot("hostNativeRoot"), "release"),
    )
    val hostLibDir = candidates.firstOrNull { dir ->
        dir.isDirectory && (
            File(dir, "libhearth_uniffi.dylib").isFile ||
                File(dir, "libhearth_uniffi.so").isFile ||
                File(dir, "hearth_uniffi.dll").isFile
            )
    } ?: candidates.last()
    if (hostLibDir.isDirectory) {
        systemProperty("jna.library.path", hostLibDir.absolutePath)
    }
}
