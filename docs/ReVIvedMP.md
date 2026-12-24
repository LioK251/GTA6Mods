# ReVIvedMP · Private music sync

Use the same GTA6Mods ZIP for story mode and multiplayer. The multiplayer features are experimental. The server and audio code have been checked on one Windows PC with simulated peers. A live game with separate PCs still needs verification.

## Set up three players

1. Install the [ReVIvedMP launcher and server](https://revive.mp/download/) separately. This integration targets 0.1.173 with Launcher 4.1.22, VODKA and ViceHook. Each player needs a working game installation.
2. Connect all three PCs to one trusted LAN or private VPN, such as Radmin VPN. Start a password-protected local server with `max_players = 3` on the host's LAN or VPN address. Leave the server listing key empty. See [hosting requirements](https://revive.mp/docs/getting-started/system-requirements/).
3. Close the game on every PC. Merge the release ZIP's `mods` directory into the folder beside `vodka.exe`. Keep `Radio.asi` and `Radio/RadioHost.exe` together. Use the same build everywhere.
4. The host copies [MusicSync.ini](../examples/MusicSync.ini) to `mods/MusicSync.ini` and fills in the server address and a new room key. The host shares this file privately with both friends. **If you received a private invitation**, use its MusicSync.ini instead. Keep the same key on all three PCs.
5. Use Direct Join on all PCs, including the host. Enter the same server IP and port as the configuration. Keep the launcher's experimental Spotify integration off. Turn on Windows automatic time synchronization and restart the game after editing settings.

```ini
[ReVIvedMP]
Server = 192.168.1.20:7777
Peers = auto
Room =
Clubs = true
Nearby = true
```

Replace the example address. Generate the 32 hexadecimal characters for `Room` with `[guid]::NewGuid().ToString("N")` in PowerShell. Keep this value separate from your game password. The host's RadioHost process relays timing updates for up to three clients while the host is playing. No list of friend addresses is needed.

The default game port is UDP 7777, plus TCP 7777 for optional voice. Music uses UDP 27778 on the host. Keep it on a trusted private network and do not forward it to the internet. The VPN provides encryption. The room key filters membership. Packets carry timing, station, approximate in-game car position and playback state. Desktop stations also send artist and title. Audio files and account credentials stay local. ReVIvedMP's public relay does not carry these music packets.

## Pick the music

**Local FM** is the easiest way to hear the same songs automatically. Place identical MP3, WAV, FLAC or OGG Vorbis files with matching filenames in `mods/Radio/tracks/` on each PC. With that folder empty, the station plays the NINE1NINE folder followed by THE_VAULT. Set `LocalFM = true` or `false` under `[Stations]` in `mods/Radio/Radio.ini` to control the station. In multiplayer the station is enabled unless explicitly disabled.

**ClubVibes** uses `mods/ClubVibes/tracks/NINE1NINE/` and `mods/ClubVibes/tracks/THE_VAULT/`. Each playlist follows a separate repeating UTC timeline in filename order. Entering later joins the current track. Use matching music on all PCs and restart after changing files.

**Spotify and YouTube Music** use each player's signed-in Spotify Desktop or LazyTune session. Open the same recording in the same service. Passengers tune to the same added station. On foot, play briefly and pause to prepare a matching track. The player must expose its timeline and accept seeking through Windows media controls. Ads, live streams, unavailable controls and different versions of a recording can prevent matching. The mod cannot choose a new track from another account.

## Check your session

Start the engine and tune to Local FM. Have a friend walk up with no custom station playing. The nearest driver's music fades in within 32 metres and stops when the car leaves. Then enter a club at different times. Clock differences, latency, nearby cars and player buffering can affect what you hear.

Look for `music sync requested=true`, `seat lookup=true` and `shared playlist=true` in `mods/ViceHook.log`. Seat lookup is required for driver broadcasts. If a friend hears a different song, compare clocks and sorted filenames. Confirm that the host is in game and UDP 27778 can reach the host over the VPN.

## Turn features off

- Leave `Server` blank to disable multiplayer sync. Normal solo launches do not use the network.
- Leave `Peers` blank for clock-based playlists only. Advanced users can also list every LAN or VPN IPv4 address, including their own, separated by commas for direct mode. Direct mode requires UDP 27778 on every PC.
- Set `Clubs = false` to keep the original club playlist behavior.
- Set `Nearby = false` to disable automatic listening outside a selected station.
