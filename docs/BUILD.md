# Building GTA6Mods

The release uses Rust 1.91.1 and the Windows x64 MSVC toolchain. Install the Visual Studio C++ build tools and a Windows SDK. In PowerShell at the repository root, run

```powershell
$env:RUSTFLAGS="--remap-path-prefix=$env:USERPROFILE=/home/build --remap-path-prefix=$((Get-Location).Path)=/src -C link-arg=/Brepro"
cargo build --release --workspace --locked
cargo fmt --all -- --check
cargo clippy --release --locked --workspace --all-targets -- -D warnings
cargo test --release --workspace --locked
```

| Output in `target/release/` | Install relative to `vodka.exe` |
| --- | --- |
| `Radio.dll` | `mods/Radio.asi` |
| `RadioHost.exe` | `mods/Radio/RadioHost.exe` |
| `ClubVibes.dll` | `mods/ClubVibes.asi` |
| `DiscordPresence.dll` | `mods/DiscordPresence.asi` |

## Additional checks

The default test run skips tests that require local audio hardware or a populated music library. The release run included the isolated WASAPI test and the club library test. The 1.1.0 run includes a three-member private room, four simulated direct peers, local file playback into the radio buffer, late club arrivals and mixer restoration. These cover station switches, re-entry with the engine running, delayed playback status, irregular packet sizes, split writes at the ring boundary, vehicle entry fades, station wheel timing and selection with multiple USB controllers. The USB endpoint probe was excluded because no compatible four-channel device was available.

```powershell
cargo test --release --workspace --locked -- --include-ignored --skip probe_usb_properties --test-threads=1
cargo test --release --workspace --locked probe_usb_properties -- --ignored --nocapture
```

The library test reads audio from `../mods/ClubVibes/tracks/` relative to the repository. The Discord tests use a local simulator. The USB probe checks endpoint properties without starting vibration.

For an in-game check, switch between the three stations, open the map, pause manually and exit a running car. Visit both clubs and check the transition at each entrance. Check the player volume after exiting the game. The final v1.1.0 package has not been road-tested in a new game session.
