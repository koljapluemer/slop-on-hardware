# expensive-flashcard

A spaced-repetition flashcard trainer that owns the whole device: no Android, no iOS, just
our own program on top of a Linux kernel, drawing straight to the framebuffer.

| Device | State | Folder |
|---|---|---|
| Samsung Galaxy J2 (SM-J200H, 2015) | **works**: app runs as PID 1 on Samsung's stock 3.10 kernel | [`samsung-galaxy-j2-flashcard-trainer/`](samsung-galaxy-j2-flashcard-trainer/) |
| iPad 2 Wi-Fi (iPad2,1, A1395) | **Linux 6.12 boots** (Project Cascadia, RAM root); hello world draws and takes touch; app port next | [`ipad-gen2/`](ipad-gen2/) |
| ZTE Amazing X5 (Taiwan Mobile, MT6752, 2015) | probed over adb/fastboot; software 3D brain renders at ~23 fps on the phone; brain-atlas dual-choice app planned | [`taiwan-mobile/`](taiwan-mobile/) |
| iPad 1 3G (iPad1,1, A1337) | researched only; no usable Linux for the A4 | [`ipad-gen1/`](ipad-gen1/) |
