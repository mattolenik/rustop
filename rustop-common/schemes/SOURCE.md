# Source

- Repository: https://github.com/tinted-theming/schemes
- Branch: spec-0.11
- Commit: 6f92e2d42f1ecff784a7a7b2e1dc9da00a97b8b6
- Date: 2026-12-22

The 374 YAML files are unmodified copies of everything in its `base16/` folder, and they are distributed under the MIT licence in `LICENSE` beside this file. One has another name here: `cyberpunk.yml` is `cyberpunk.yaml`.

`make install` copies every file in this folder to `$XDG_DATA_HOME/rustop/themes/`, where the programs read them: adding a scheme is adding its file. No program has them compiled in but the two Gruvbox medium ones; `build.rs` lists them all for the tests (`BUILTIN`).
