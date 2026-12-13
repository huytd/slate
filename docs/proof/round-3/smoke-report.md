# Smoke test: 11 passed, 0 failed

binary: `target/release/slate` · commit `aae264c` (+ uncommitted changes)

| | Step | Screenshot | Check |
|---|---|---|---|
| ✅ | launch (window mapped) | `01-launch.png` | 237ms to window |
| ✅ | idle: no re-renders |  | 0 renders in 3 s on the welcome page |
| ✅ | go to file, type, save | `03-edit-save.png` | sessions.py line 1 == '# smoke-edit' |
| ✅ | go to symbol | `04-goto-symbol.png` | marker landed on 'class Session' |
| ✅ | go to line | `05-goto-line.png` | line 20 starts with marker |
| ✅ | undo + save |  | marker removed again |
| ✅ | edit + save 125k-line file | `06-large-file.png` | line 100000 starts with marker |
| ✅ | find in files | `07-find-in-files.png` | no crash; see screenshot |
| ✅ | terminal runs a command | `08-terminal.png` | terminal-ok.txt written in workspace |
| ✅ | changes panel | `09-changes.png` | no crash; see screenshot |
| ✅ | no errors logged |  | 0 error lines |
