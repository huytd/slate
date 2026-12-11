# gpui-macros 0.3.0 (vendored, Apache-2.0)

One-line fix in `src/derive_inspector_reflection.rs`: upstream uses the unstable
`str::trim_prefix_suffix` API (`line.trim_prefix(' ')`), which does not compile on the
stable rustc this project is built with. Replaced with the stable equivalent
`line.strip_prefix(' ').unwrap_or(&line)`. Drop this vendored copy once upstream
compiles on stable again.
