# YouTube player probe

Throwaway. Shows the client's YouTube player (`crates/owncord-platform/src/player`)
in a GPUI window through the patched native views (D-455), on Windows. It walks
through the states the client needs: at rest, under a menu, scrolled half out,
scrolled out, back, and closed. `scripts/run.ps1` photographs each state, points
and clicks at the player, and samples the private memory of the process tree.

YouTube asks build machines to sign in, so playback itself is measured by hand.
