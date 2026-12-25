# Android demo mode, and signing in for Play review

The Android app opens on a connect screen, and no Beam server can be named there for someone who
does not run one: the project operates no server and issues no accounts. **Try the demo** on that
screen opens the app on sample data it carries itself
([#615](https://github.com/justin13888/beam/issues/615), FR-707). It is how a Google Play reviewer,
or anyone deciding whether to set up a server, sees the app.

## Play Console: Sign in details

The answer to **App content → Sign in details**. Submit it only once a build containing the demo has
been uploaded; until then the reviewer would look for a button that is not there. Change this file
first when the app changes, and Play Console after it is merged.

* Is any part of the app restricted: **Yes**.
* Username and password: none.
* Instructions, as written:

> Beam connects to a media server that users host themselves. We don't operate a server or issue
> accounts. To review the app without one, tap "Try the demo" on the first screen. No username or
> password is needed. The demo includes browsing, playback, settings and the admin screens, using
> sample data.

### What a reviewer does

1. Install and open the app. The first screen is **Connect to your Beam server**.
2. Tap **Try the demo**. Home opens, with a **Demo: sample data** bar that stays on every screen
   but the player.
3. Tap a title, then **Play** or **Resume**. The clip plays with no network.
4. **Libraries**, **Explore**, **Settings → Watch history** and **Settings → Administration** open
   the rest.
5. Tap **Leave demo** to go back to the connect screen.

### If Google does not accept it

[Google's requirements](https://support.google.com/googleplay/android-developer/answer/15748846?hl=en)
speak of demo *accounts* and do not mention a demo mode, so a reviewer may still ask for credentials.
The fallback is a hosted demo server with an account kept for reviewers. Nothing here provides one.

## What the demo does

* **It uses no network.** Its catalog is built in the app, its artwork and clips are resources of
  the app, and its repositories have no HTTP client. Downloads the viewer had already started from
  their own server go on in the background; the demo neither stops nor shows them.
* **It changes nothing on the device.** The viewer's servers, sessions, downloads, settings and
  queued progress stay as they were. Queued progress is not sent while the demo is shown, and is
  once it is left. The home-screen widget always shows the viewer's own server.
* **It forgets.** Watched state, progress, settings and admin changes are held in memory and gone on
  leaving. A demo the system ended in the background opens again afresh.
* **Downloads are off**, and say so on the Downloads tab and when Download is tapped.
* **Signing out, and adding a server, leave it.** The demo is its own only server.

The code is `beam-android/core/ffi/src/main/kotlin/dev/beam/android/core/ffi/demo/`. Screens inject a
repository and get whichever side is shown (`DemoModule`); what runs behind them and must not
follow the demo asks for the `@RealServers` one.

## Bundled media

All of it is by the Blender Foundation or Blender Studio, under a Creative Commons Attribution
licence. The credit is in each title's description in the app, and here:

| File in `core/ffi/src/main/res/` | Work and credit | Licence | Source | Changes |
|---|---|---|---|---|
| `raw/demo_clip_big_buck_bunny.mp4` | *Big Buck Bunny* trailer, © 2008 Blender Foundation, www.bigbuckbunny.org | [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/) | [trailer_480p.mov](https://download.blender.org/peach/trailer/trailer_480p.mov) | Scaled to 640x360, re-encoded, audio mixed to stereo |
| `raw/demo_clip_sintel.mp4` | *Sintel* trailer, © Blender Foundation, durian.blender.org | CC BY 3.0 | [sintel_trailer-480p.mp4](https://download.blender.org/durian/trailer/sintel_trailer-480p.mp4) | As above |
| `drawable-nodpi/demo_poster_big_buck_bunny.webp` | *Big Buck Bunny* poster, © 2008 Blender Foundation, www.bigbuckbunny.org | CC BY 3.0 | [Commons](https://commons.wikimedia.org/wiki/File:Big_buck_bunny_poster_big.jpg) | Cropped, scaled, WebP |
| `drawable-nodpi/demo_poster_sintel.webp` | A frame of the *Sintel* trailer, © Blender Foundation, durian.blender.org | CC BY 3.0 | [sintel_trailer-720p.mp4](https://download.blender.org/durian/trailer/sintel_trailer-720p.mp4) | Cropped, brightened, scaled, WebP |
| `drawable-nodpi/demo_poster_tears_of_steel.webp` | *Tears of Steel* poster, (CC) Blender Foundation, mango.blender.org | CC BY 3.0 | [Commons](https://commons.wikimedia.org/wiki/File:Tos-poster.png) | Cropped, scaled, WebP |
| `drawable-nodpi/demo_poster_cosmos_laundromat.webp` | *Cosmos Laundromat* poster, Andy Goralczyk and the Blender Foundation, 2015, cloud.blender.org | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) | [Commons](https://commons.wikimedia.org/wiki/File:CosmosLaundromatPoster.jpg) | Cropped, scaled, WebP |
| `drawable-nodpi/demo_poster_sprite_fright.webp` | *Sprite Fright* poster, Blender Studio, studio.blender.org | CC BY 4.0 | [Commons](https://commons.wikimedia.org/wiki/File:Sprite_Fright-movie_poster.jpg) | Cropped, scaled, WebP |
| `drawable-nodpi/demo_poster_caminandes.webp`, `demo_still_caminandes_1.webp` | *Caminandes: Llama Drama* cover, Pablo Vazquez, Beorn Leonard and Francesco Siddi, caminandes.com | CC BY 3.0 | Wikimedia Commons, "Caminandes - Episode 1 - Llama Drama - Cover thumbnail" | Cropped, scaled, WebP |
| `drawable-nodpi/demo_still_caminandes_2.webp` | *Caminandes: Gran Dillama* frame, Blender Foundation, caminandes.com | CC BY 3.0 | Wikimedia Commons, "Caminandes - Episode 2 - Gran Dillama" | Scaled, WebP |
| `drawable-nodpi/demo_still_caminandes_3.webp` | *Caminandes: Llamigos* cover, Blender Foundation, caminandes.com | CC BY 4.0 | Wikimedia Commons, "Caminandes - Episode 3 - Llamigos - Cover thumbnail" | Scaled, WebP |

Only *Big Buck Bunny* and *Sintel* have their own clip. Every other title plays one of the two, and
its description says which.
