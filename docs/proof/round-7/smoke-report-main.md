# Smoke test: 12 passed, 1 failed

binary: `/tmp/claude-0/s/200462349590/scratchpad/slate-main` · commit `b0705d6` (+ uncommitted changes)

| | Step | Screenshot | Check |
|---|---|---|---|
| ✅ | launch (window mapped) | `01-launch.png` | 239ms to window |
| ✅ | idle: no re-renders |  | 0 renders in 3 s on the welcome page |
| ✅ | go to file, type, save | `03-edit-save.png` | sessions.py line 1 == '# smoke-edit' |
| ✅ | go to symbol | `04-goto-symbol.png` | marker landed on 'class Session' |
| ✅ | go to line | `05-goto-line.png` | line 20 starts with marker |
| ✅ | undo + save |  | marker removed again |
| ✅ | find in file | `05b-find.png` | marker landed on 'def mount' |
| ❌ | find and replace | `05c-replace.png` | one line changed, OrderedDict → ODICT |
| ✅ | edit + save 125k-line file | `06-large-file.png` | line 100000 starts with marker |
| ✅ | find in files | `07-find-in-files.png` | 1 hit; clicking it lands on 'def merge_setting' |
| ✅ | terminal runs a command | `08-terminal.png` | terminal-ok.txt written in workspace |
| ✅ | changes panel → diff → viewed | `10-diff.png` | sessions.py marked viewed in .git/git-review |
| ✅ | no errors logged |  | 0 error lines |
