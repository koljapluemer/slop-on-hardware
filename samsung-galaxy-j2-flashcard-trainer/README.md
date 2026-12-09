# expensive-flashcard

A spaced-repetition flashcard trainer running as **PID 1** on a Samsung Galaxy J2 (SM-J200H, 2015):
Samsung's stock Linux 3.10 kernel, no Android — one static Rust binary draws straight to the
framebuffer and reads touch/keys from evdev.

- `init/` — the Rust PID 1 + app (FSRS-5 scheduler, software renderer with minimal Arabic shaping)
- Decks and review logs live in `~/vault/flashcards/` on the PC (format: its `README.md`);
  `scripts/sync.py` copies them to the SD card and the phone's reviews back
- `scripts/` — boot image tool, build, deploy/shell over USB serial, backups, font subsetting
- `NOTES.md` — verified hardware facts, partition safety rules, workflow
- `doc/roadmap.md` — open work

```
scripts/fetch-busybox.sh && scripts/build-recovery.sh   # -> build/recovery-fcinit.img
scripts/deploy.py build/recovery-fcinit.img             # -> KERNEL slot; phone must be running fcinit, USB attached
.venv/bin/python scripts/sync.py                        # decks to the phone, its reviews back (USB attached)
```
