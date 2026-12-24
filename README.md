<p align="center">
  <img src="docs/cover.png" width="100%" alt="GTA6 Mods — Radio, ClubVibes and Discord Presence over a sunset skyline">
</p>

<p align="center">
  <a href="https://github.com/LioK251/GTA6Mods/releases/download/v1.1.0/GTA6Mods-1.1.0-windows-x64.zip"><strong>Download for Windows x64 ↓</strong></a>
  &nbsp; · &nbsp; <a href="#installation">Installation</a>
  &nbsp; · &nbsp; <a href="https://github.com/LioK251/GTA6Mods/releases/tag/v1.1.0">Release notes</a>
  &nbsp; · &nbsp; <a href="docs/README.ru.md">По-русски</a>
</p>

# GTA6Mods

Play your own station on the radio wheel, give each nightclub a playlist, and show your city on Discord. **One download covers story mode and private ReVIvedMP sessions.** Each plugin also works independently.

> **Compatibility** &nbsp; Windows x64 · VODKA · [ViceHook 0.29.2](https://github.com/0x000NULL/vicehook)

| Plugin | In the game | What you need |
| :--- | :--- | :--- |
| **[Radio](#radio)** | Local FM, Spotify and YouTube Music on the native radio wheel | Your own files, Spotify Desktop or [LazyTune](https://github.com/LioK251/lazytune/releases/latest) for YouTube Music |
| **[ClubVibes](#clubvibes)** | Separate playlists for NINE1NINE and THE VAULT, with beat-reactive lights and optional controller feedback | Your own MP3, WAV, OGG or FLAC files |
| **[Discord Presence](#discord-presence)** | A single location line, such as `In Vice City` | Discord Desktop with activity sharing enabled |

## Play together

**[Set up a private three-player session](docs/ReVIvedMP.md)** · [MusicSync.ini](examples/MusicSync.ini)

Local FM and both clubs follow a shared clock. Friends with matching files can walk up to a car or enter a club and hear the song already in progress. Desktop players require a matching track on each account. Multiplayer is experimental and activates only for the server you configure.

## Installation

1. Close the game and wait for `RadioHost.exe` to exit. Back up your existing `mods` directory outside the game folder.
2. Download **[GTA6Mods-1.1.0-windows-x64.zip](https://github.com/LioK251/GTA6Mods/releases/download/v1.1.0/GTA6Mods-1.1.0-windows-x64.zip)**. Extract it and merge the **contents of `mods`** into the `mods` folder next to `vodka.exe`.
3. Keep the plugins you want. **Always install `Radio.asi` and `Radio/RadioHost.exe` together.** Existing playlists and INI files can stay in place.

```text
mods/
├── Radio.asi
├── Radio/
│   ├── RadioHost.exe
│   └── tracks/
├── ClubVibes.asi
├── ClubVibes/
│   └── tracks/
│       ├── NINE1NINE/
│       └── THE_VAULT/
└── DiscordPresence.asi
```

The ZIP contains the plugins and helper. Install VODKA, ViceHook and the desktop apps separately. No game files, music, accounts or personal settings are included.

## Radio

### Local FM

Put MP3, WAV, FLAC or OGG Vorbis files in `mods/Radio/tracks/` and restart the game. Local FM plays them in filename order. When the folder is empty, enabling Local FM uses the tracks from NINE1NINE followed by THE VAULT. Your dedicated radio playlist takes priority as soon as it contains a supported file.

### Spotify and YouTube Music

Sign in to your desktop player, choose a track and get into a vehicle with the engine running. Open the radio wheel and select **Spotify** or **YouTube Music**. The helper starts automatically. With the engine running, you can walk away and hear the music fade with distance.

Edit `mods/Radio/Radio.ini`. If the file is missing, copy [the example](examples/Radio.ini) there. For a portable player, set its full executable path under `[Apps]`. Blank paths use standard installation folders.

### Station switches

Set any station to `false` under `[Stations]` to hide it, then restart the game. With no settings, Spotify and YouTube Music are enabled. Local FM appears when you add radio files or join a configured multiplayer session. Set `LocalFM = true` to keep it available in story mode with your club tracks. Disabling all three skips RadioHost. The original GTA stations stay available.

```ini
[Radio]
VolumeDb = 0.0

[Stations]
Spotify = true
YouTubeMusic = true
LocalFM = true

[Apps]
SpotifyPath =
LazyTunePath =
```

When you enter a car, the plugin fades in the audio. If you leave the engine running, the plugin keeps the selected player connected while you get back in. The station wheel stays audible while you browse.

The helper uses Windows process loopback to route the selected player into GTA at 48 kHz. It temporarily lowers the player's own Windows mixer level to avoid double playback. Let the helper exit normally so it can restore that level.

<details>
<summary><strong>Troubleshooting silence and menu audio</strong></summary>

- **Silent station** — check that the desktop player has a track queued, its Windows session is unmuted and your system supports [WASAPI process loopback](https://learn.microsoft.com/en-us/samples/microsoft/windows-classic-samples/applicationloopbackaudio-sample/). Look for `PCM reached the game deck` or `waiting for PCM` in `mods/ViceHook.log`.
- **Manual pause** — resume in the player. Returning from a menu alone does not send Play. Switching to the other added station and back requests playback again.
- **Menus** — the radio mutes when you leave the game world, during loading, or after 180 ms without game clock progress. The player can keep running. Slow motion and overlays alone do not mute the radio.
- **Quiet player after a crash** — if the helper was force-closed, check the player's volume in Windows Volume Mixer.

</details>

## ClubVibes

Drop music into either club folder before entering the venue. Files play in filename order from a variable starting track. Leave a folder empty to keep the original soundtrack. The car station THE VAULT is independent of the club.

Copy [ClubVibes.ini](examples/ClubVibes.ini) to `mods/ClubVibes/ClubVibes.ini` to customize the mix. Loudness adjustment happens during playback and leaves your files untouched.

| Setting | Default | Effect |
| :--- | ---: | :--- |
| `Volume` | `0.78` | Indoor reference level, adjustable from 0 to 1 |
| `TargetLufs` | `-21` | Per-track loudness target, limited by peak headroom |
| `Lights` | `true` | Beat-reactive club lighting |
| `BassShake` | `true` | Camera movement on bass drops |
| `Haptics` | `0.65` | Controller intensity from 0 to 1. Set to 0 to disable |

**DualSense on [VODKA 0.9.2](https://git.gtahub.st/skuza/vodka/releases/tag/v0.9.2)** · With a single compatible USB pad, ClubVibes can mix bass on channels 3 and 4 at 48 kHz alongside VODKA. It leaves the speaker channels silent in its own stream. This separate signal can add to the game's vibration and has its own intensity setting. Reduce `Haptics` if the combined effect is too strong. Set it to 0 to disable club feedback.

Bluetooth, ambiguous USB controller matches and unsupported audio formats use in-game pulses when available. Check `ClubVibes: feedback` in `mods/ViceHook.log` to see which route is active.

## Discord Presence

Start Discord Desktop and enable activity sharing. The plugin displays the city or surrounding region, falling back to `In Leonida` until coordinates are available. It omits movement labels, vehicle names and elapsed time. Remove `DiscordPresence.asi` while the game is closed to disable sharing.

---

**[Build & test](docs/BUILD.md)** &nbsp; · &nbsp; **[Credits & licenses](THIRD-PARTY.md)** &nbsp; · &nbsp; **[Report an issue](https://github.com/LioK251/GTA6Mods/issues)**

For rollback, close the game and restore your backup or remove the installed ASI files and helper. Keep your music and settings. When reporting issues, include the game build and relevant log lines with personal paths removed.

*An independent community project. Unaffiliated with Rockstar Games, Take-Two, Spotify, YouTube or Discord.*
