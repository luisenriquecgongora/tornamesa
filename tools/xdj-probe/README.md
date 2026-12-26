# xdj-probe

Step 0 of Tornamesa Live (JEF-6403D519). It answers two questions about a DJ console connected by USB:

1. What does it send to the computer when you use each button, jog wheel and fader?
2. Can two songs reach two separate mixer channels?

It only listens and plays sound. It writes nothing except its own report, `xdj-probe-<time>.txt`, in the
current folder. It is not part of the Tornamesa app or its build.

```mermaid
flowchart LR
    console["Console (USB)"]:::external -- "MIDI · HID" --> sum["summary.rs<br/>what each control sent"]:::ours
    songs["Two songs<br/>read only"]:::input --> snd["sound.rs<br/>beeps · songs per channel pair"]:::ours
    snd --> asio["asio.rs<br/>console's ASIO driver"]:::ours --> console
    snd -- "no ASIO driver" --> sys["cpal<br/>system audio"]:::external --> console
    sum & snd --> report["Report file"]:::output
    classDef ours fill:#dbeafe,stroke:#2563eb,color:#1e3a8a
    classDef input fill:#ede9fe,stroke:#7c3aed,color:#3b0764
    classDef output fill:#dcfce7,stroke:#16a34a,color:#14532d
    classDef external fill:#f3f4f6,stroke:#6b7280,color:#374151
```

## Use

1. Close Serato and rekordbox. Turn the console's **master volume down**.
2. Connect the console by USB and turn it on.
3. Run, with two songs of your choice:

   ```
   cd tools/xdj-probe
   cargo run --release -- "F:\Music\song1.mp3" "F:\Music\song2.mp3"
   ```
4. Follow the questions on screen. Type `s` to skip a control and `q` to stop.

`--list`, `--controls` and `--sound` run one part only; `--device <name>` picks another audio device.

## Good to know

- `asio.rs` declares the driver interface itself. It uses no Steinberg SDK code.
- "late" callbacks are audible gaps: the driver asked for sound more than two buffers after the last time.
- Libraries: cpal (Apache-2.0), midir (MIT), hidapi (MIT), symphonia (MPL-2.0).
