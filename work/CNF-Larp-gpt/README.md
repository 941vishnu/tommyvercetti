# larp

A modified version of [VIctory](https://github.com/Marvisak/VIctory), a
compatibility layer that runs an Xbox Series title natively on Windows from
files the user supplies.

**This repository contains no game files, code or assets.** You need your own
copy of the game. It is not affiliated with or endorsed by the game's
developer or publisher.

## Important Steps

https://github.com/Orbmu2k/nvidiaProfileInspector/releases/download/v3.0.2.3/nvidiaProfileInspector.zip

1. launch nvidiaProfileInspector.exe

2. top left, click new, name it cnf

3. right side next to search, click sort icon (three horizontal bars)

4. tick all the boxes

5. search settings for 0x001abc0f 

6. change 0x00000000 to 0x40000000

7. topbar, click add application (green button)

8. browse to game, select game_scarlett_master.exe, click ok

9. topbar, click add application (green button)

10. search for cnf's .exe, victory.exe, click ok

11. topright, apply changes


## Credits

- **[VIctory](https://github.com/Marvisak/VIctory)** by Marvisak and its
  contributors is the base of everything here. Licensed GPL-3.0-or-later; so
  is this fork.
- **[XCL](https://github.com/ivall/xcl)** by ivall and its contributors
  (GPL-2.0-only) was used as a reference for how the same title behaves under
  another layer. Fixes inspired by it were written anew in VIctory's code.

## Building

Requirements: Windows 10/11 x64, Rust (pinned in `rust-toolchain.toml`), a
C++17 compiler, and `dxc` (the one `DXC` names, else the newest of the Windows
Kits, else `dxc` on the path).

```powershell
cargo build --release -p larp
target\release\larp.exe run <game dir>\<the title's exe> --execute
```

## License

GPL-3.0-or-later. See [LICENSE](LICENSE).
