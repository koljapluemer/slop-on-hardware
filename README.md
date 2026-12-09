# expensive-flashcard

This project repurposes aging personal devices we own to keep them in use and out of the
e-waste stream. The original project is a dedicated spaced-repetition flashcard trainer
that runs directly on a Linux kernel and draws to the framebuffer. Other projects reuse
the same hardware for learning tools and makerspace displays.

| Device | State | Folder |
|---|---|---|
| Samsung Galaxy J2 (SM-J200H, 2015) | **works**: app runs as PID 1 on Samsung's stock 3.10 kernel | [`samsung-galaxy-j2-flashcard-trainer/`](samsung-galaxy-j2-flashcard-trainer/) |
| iPad 2 Wi-Fi (iPad2,1, A1395) | **Linux 6.12 boots** (Project Cascadia, RAM root); hello world draws and takes touch; app port next | [`ipad-gen2/`](ipad-gen2/) |
| ZTE Amazing X5 (Taiwan Mobile, MT6752, 2015) | probed over adb/fastboot; software 3D brain renders at ~23 fps on the phone; brain-atlas dual-choice app planned | [`taiwan-mobile/`](taiwan-mobile/) |
| HTC One X+ (enrc2b, Tegra 3, 2012) | unlocked, TWRP in recovery, full backup taken, wiped; own PID 1 on the 3.1.10 kernel planned | [`htc-one-x-plus/`](htc-one-x-plus/) |
| Huawei Ascend Y330-U01 | camera and storage bring-up for a makerspace photo gallery | [`huawei-y330/`](huawei-y330/) |
| MacBook Pro 13" mid 2009 (A1278, MacBookPro5,5) | inventory done (battery at 32 %, clock resets); dedicated plaintext note-taking machine planned | [`macbook-pro-2009/`](macbook-pro-2009/) |
| iPad 1 3G (iPad1,1, A1337) | researched only; no usable Linux for the A4 | [`ipad-gen1/`](ipad-gen1/) |
