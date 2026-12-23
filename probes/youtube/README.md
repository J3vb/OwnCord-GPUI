# YouTube probe

Throwaway. Plays one video through YouTube's own embedded player in the system
web view and measures the memory of the whole process tree before, while and
after the web view exists. Run it with `scripts/run.ps1` (Windows) or
`scripts/run.sh` (Linux, needs WebKitGTK 4.1 and Xvfb), or through the
"YouTube probe" workflow; the numbers land in `dist/`.
