# Smoke test: 21 passed, 0 failed

binary: `target/release/slate` · commit `bb33289` (+ uncommitted changes)

| | Step | Screenshot | Check |
|---|---|---|---|
| ✅ | launch (window mapped) | `01-launch.png` | 112ms to window |
| ✅ | idle: no re-renders |  | 0 renders in 3 s on the welcome page |
| ✅ | go to file, type, save | `03-edit-save.png` | sessions.py line 1 == '# smoke-edit' |
| ✅ | go to symbol | `04-goto-symbol.png` | marker landed on 'class Session' |
| ✅ | go to line | `05-goto-line.png` | line 20 starts with marker |
| ✅ | undo + save |  | marker removed again |
| ✅ | find in file | `05b-find.png` | marker landed on 'def mount' |
| ✅ | find and replace | `05c-replace.png` | one line changed, OrderedDict → ODICT |
| ✅ | picker dismissed → find | `05d-find-after-picker.png` | marker landed on 'def send' |
| ✅ | close tab → keys reach the next tab | `05e-after-close.png` | marker typed into sessions.py |
| ✅ | many tabs → active tab in view | `05f-many-tabs.png` | 1493 px of the active tab's highlight in the tab bar |
| ✅ | editor menu → toggle comment | `05g-editor-menu.png` | line 9 == '# import os' |
| ✅ | markdown view → double-click → source | `05h-markdown-view.png` | no keys reached the file; line 30 starts with the marker |
| ✅ | edit + save 125k-line file | `06-large-file.png` | line 100000 starts with marker |
| ✅ | find in files | `07-find-in-files.png` | 1 hit; clicking it lands on 'def merge_setting' |
| ✅ | find in files: results in path order | `07b-results-order.png` | first file is models.py; its match row opens line 772 |
| ✅ | terminal runs a command | `08-terminal.png` | terminal-ok.txt written in workspace |
| ✅ | tree folder menu → terminal there | `08b-tree-menu.png` | shell cwd is requests/ |
| ✅ | changes panel → diff → 'v' viewed | `10-diff.png` | sessions.py marked viewed in .git/git-review |
| ✅ | new tab → save as | `11-save-as.png` | notes/hello.py == 'print(len([x]))'; no file named untitled |
| ✅ | no errors logged |  | 0 error lines |
