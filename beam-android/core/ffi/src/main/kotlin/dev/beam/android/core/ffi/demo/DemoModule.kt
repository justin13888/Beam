package dev.beam.android.core.ffi.demo

import dagger.Binds
import dagger.Module
import dagger.hilt.InstallIn
import dagger.hilt.components.SingletonComponent
import dev.beam.android.core.ffi.preferences.PreferencesRepository
import dev.beam.android.core.ffi.repository.AdminRepository
import dev.beam.android.core.ffi.repository.CatalogRepository
import dev.beam.android.core.ffi.repository.PlaybackRepository
import dev.beam.android.core.ffi.repository.ServerRepository
import dev.beam.android.core.ffi.repository.SessionRepository
import dev.beam.android.core.ffi.repository.TelemetryRepository
import javax.inject.Qualifier

/**
 * A repository over the viewer's own servers and settings, whatever the demo
 * shows.
 *
 * For what goes on behind the screens and must not follow the demo: the widget,
 * downloads, and sending queued progress. A screen injects the plain interface.
 */
@Qualifier
@Retention(AnnotationRetention.BINARY)
public annotation class RealServers

/**
 * What a screen gets when it asks for a repository: the demo while it is on,
 * and the [RealServers] one otherwise.
 *
 * Apart from `FfiBindsModule`, so a test that replaces the real repositories
 * keeps the demo and the switch between the two.
 */
@Module
@InstallIn(SingletonComponent::class)
public abstract class DemoModule {
    @Binds
    internal abstract fun serverRepository(impl: SwitchedServerRepository): ServerRepository

    @Binds
    internal abstract fun catalogRepository(impl: SwitchedCatalogRepository): CatalogRepository

    @Binds
    internal abstract fun playbackRepository(impl: SwitchedPlaybackRepository): PlaybackRepository

    @Binds
    internal abstract fun sessionRepository(impl: SwitchedSessionRepository): SessionRepository

    @Binds
    internal abstract fun adminRepository(impl: SwitchedAdminRepository): AdminRepository

    @Binds
    internal abstract fun telemetryRepository(impl: SwitchedTelemetryRepository): TelemetryRepository

    @Binds
    internal abstract fun preferencesRepository(impl: SwitchedPreferencesRepository): PreferencesRepository
}
