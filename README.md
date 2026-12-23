# equinox

<div align="center">
  <img src="docs/icon.png" width="112" height="112" alt="equinox icon">
  <br>
  <b>A system-wide equalizer for Windows: per-device sound, measured headphone correction, microphone EQ and automation, in one pure-black app.</b>
  <br>
  Simple sliders for everyone, a full parametric EQ for audiophiles, and a command line for everything.
  <br><br>
  <a href="#build-from-source">Build this fork</a> · <a href="https://github.com/visiuun/equinox">Upstream project</a>
  <br><br>
  <img src="https://img.shields.io/badge/Windows-10%20%7C%2011-black?style=flat-square" alt="Windows 10 | 11">
  <img src="https://img.shields.io/badge/x64%20%7C%20x86-black?style=flat-square" alt="x64 | x86">
  <img src="https://img.shields.io/badge/license-CC%20BY--NC%204.0-black?style=flat-square" alt="CC BY-NC 4.0">
  <img src="https://img.shields.io/badge/written%20in-Rust-black?style=flat-square" alt="Rust">
</div>

**This fork** adds independent output and input setups. The screenshots below show the upstream design. The current editor also has a collapsible setup sidebar and a compact layout for smaller windows.

<p align="center">
  <img src="docs/app.png" width="100%" alt="equinox: simple mode with a headphone correction and the live spectrum">
</p>

<p align="center">
  <img src="docs/advanced.png" width="49%" alt="Advanced mode: parametric bands">
  <img src="docs/devices.png" width="49%" alt="Choosing which outputs get the EQ">
</p>

<p align="center">
  <img src="docs/automation.png" width="70%" alt="Automation rules">
</p>

## At a glance

```text
Problem   Windows has no real equalizer. Headphones and speakers need different sound, every
          headphone model has its own frequency response, and switching presets by hand is tedious.

equinox   1. Run equinox.exe and click "Install" (one Windows prompt; it sets everything up).
          2. Click "Find my headphones", pick a preset, or drag a few sliders.
          Done. Every app is EQ'd, each output can sound different, and it starts with Windows.
```

**Examples**

| You want | In the app | From a terminal |
| --- | --- | --- |
| More bass, everywhere | Pick **Bass Boost**, or drag the **Bass** fader | `eqx use "bass boost"` |
| Your headphones to sound neutral | **Find my headphones** → type the model | `eqx autoeq apply sennheiser hd 600` |
| Keep a bit of their character | Drag **Strength** to 70% | `eqx strength 70` |
| A different sound on speakers vs headphones | **Per device** → pick the device → choose a profile | `eqx use "laptop speakers" -d speakers` |
| Hear the difference | **EQ ON** button, or **Ctrl+B** / **Ctrl+Alt+E** anywhere | `eqx toggle` |
| Your microphone to sound better to others | **Input EQ** tab → **Find my microphone**, then a preset like **Voice Clarity** | `eqx mic apply sm7b` |
| Hear what your microphone sounds like | **Input EQ** tab → **Hear yourself** | `eqx mic monitor` |
| Quieter, softer sound at night | Automation → **Night mode** | (rules run in the background) |
| Footsteps louder while gaming | Automation → **While a game runs** | |
| Surgical fixes | **Advanced**: double-click the graph to add a band, drag it, scroll for Q | `eqx band add pk 3000 -2.5 2` |
| See the curve | It's the graph | `eqx curve` |

## Rigol Audio

For a Rigol MHO984 running OOS Audio firmware, open **Settings → Rigol Audio**.
Choose **Output** for Windows playback or **Input** for the Windows default microphone.
Enter the scope’s local IPv4 address, click **Connect**, and select **Audio** on the scope.

- **Output** is the default for new and existing installations. It follows the Windows multimedia playback device.
- **Input** follows the same default microphone as **Input EQ → Auto**, even when the editor has a different device selected. Mono inputs appear on both channels.
- The tray menu under **Rigol Audio** shows the source and connection state. Switch sources there or in Settings. **Send to Rigol** pauses or resumes the feed. A paused feed stays paused when you select a source.
- The source is saved. When enabled, the tray can send display data with the main window closed and after sign-in if **Start with Windows** is on. The sender opens the selected device only after the scope replies and releases it when replies stop. Changing source clears the previous signal history.
- Changing the source or address stops the old feed before saving. If saving fails, the tray pauses. Retry **Send to Rigol** or **Connect** to resume. If Equinox cannot write its pause marker, it warns you to retry before closing the app and tray.
- Use a trusted LAN. Display data, including microphone levels and waveform envelopes in Input mode, travels unencrypted over UDP port 8779. The scope must allow this PC’s address. Digital levels do not measure amplifier or speaker output. Exclusive playback may be absent.

Use `eqx scope` to inspect the configuration, `eqx scope input` or `eqx scope output` to select
a source, `eqx scope <IPv4>` to connect, and `eqx scope off` or `eqx scope on` to pause or resume.
Only the Equinox tray agent should send data. Remove any existing ScopeAudio startup shortcut
when migrating. No separate sender or .NET runtime is required.

## Why this exists

Windows has no built-in equalizer that covers every app. The best audio engine for one is [Equalizer APO](https://sourceforge.net/projects/equalizerapo/): it runs inside the Windows audio pipeline, costs nothing and adds no latency. Using it, though, means editing text files, juggling per-device sections in a config language, copying AutoEq profiles around by hand, and fighting its Device Selector.

**equinox** puts a real app on top of it. You get a live graph, simple and advanced controls, measured headphone correction, per-device sound, automation and a CLI. It installs and configures Equalizer APO for you and rewrites its config every time you move something, so you never touch a text file.

## Features

- **Everything is set up for you.** On a fresh PC, one click downloads the official Equalizer APO installer, verifies its checksum, installs it silently and enables EQ on your current output. There's one Windows prompt and no reboot in most cases.
- **Simple device picker.** A Windows 11-style list of outputs with a switch each, instead of Equalizer APO's Device Selector. After applying, equinox confirms each device really works. If a driver needs a different install mode, it tries the others automatically, and the driver's own effects are kept and restored on removal.
- **System-wide.** Every app, including games and exclusive-mode players, with no virtual cables and no added latency.
- **One sound or per device.** Give headphones, speakers and your DAC their own chain. Settings survive unplugging and come back with the device.
- **Headphone correction.** Search about 9,000 measured headphones from [AutoEq](https://github.com/jaakkopasanen/AutoEq), or import your own measurement-based EQ. A 0–150% strength slider blends between the headphone's character and the neutral target.
- **Recognises your headphones.** Bluetooth and USB headsets report their model; equinox matches it against the database and offers the right correction.
- **Microphone EQ.** The same editor for your microphone: every app that records it (Discord, OBS, games, calls) gets the EQ'd signal. Each microphone has its own chain and its own presets (Voice Clarity, Broadcast, Rumble Cut, De-Mud, Tame Harshness, Headset Mic Fix, Deep Voice).
- **Microphone library.** Corrections for popular microphones that even out the microphone's own colouring, plus generic starting points for headsets, webcams and budget USB condensers. USB microphones are recognised by name.
- **Hear yourself.** One button plays your microphone, EQ included, through your output with a level meter, so you tune by ear instead of recording and playing back.
- **"Equinox" in Windows Sound settings.** On Windows 11 24H2 and later, enabling EQ on a microphone adds **Equinox — <your EQ>** to its *Audio enhancements* box and selects it, so only the EQ runs on it: Voice Clarity and the device's own effects are taken out of the chain. Pick something else there any time to switch back. Microphones only (like Voice Clarity, it isn't offered for speakers or headphones). Not there? The Input EQ page offers **Add it**, and **Settings → Equalizer APO** has **Add "Equinox" to Sound settings** / **Repair Sound settings entry** (`eqx apo pack` from the command line), which installs it if missing, restarts Windows audio so it gets listed, and selects it on your EQ'd microphones.
- **Works around Windows Voice Clarity.** Windows 11 puts its own voice effect on most USB microphones and then never loads the EQ. equinox notices, switches the microphone to its own effects (no admin prompt) and can measure that the EQ is really in the signal.
- **Always-current libraries.** The headphone index and the microphone library are checked for updates every time equinox starts; the last copy is kept for offline use.
- **Upstream release notices.** Optional GitHub checks link to the latest upstream release. This fork keeps your installed binaries in place.
- **Simple mode:** four large faders (Bass, Warmth, Clarity, Air) and eleven presets (Flat, Bass Boost, Warm, Bright, V-Shape, Vocal, Late Night, Footsteps, Treble Tame, Laptop Speakers, Loudness).
- **Advanced mode:** unlimited parametric bands (peak, low/high shelf, low/high pass, notch, band pass) with exact frequency, gain and Q.
- **Interactive graph** using the same RBJ biquads Equalizer APO runs, so what you see is what you hear. It shows the correction, your sound and the combined response over a **live spectrum of what's playing** (or of your microphone).
- **Automatic headroom.** Auto preamp reduces gain to compensate for the estimated peak boost.
- **Honest A/B.** Bypass is level-matched, so "on" doesn't win just by being louder.
- **Automation.** Rules switch setup, profile, bypass or correction strength when an output becomes the default, during a time window, or while an app runs.
- **Global hotkeys:** Ctrl+Alt+E bypass, Ctrl+Alt+. and Ctrl+Alt+, for next and previous output setup.
- **Command line** (`eqx`) for everything, with `--json` output for scripts, Stream Deck and AutoHotkey. The open app updates live.
- **Import and export** Equalizer APO, AutoEq `ParametricEQ.txt`, REW filter exports, `GraphicEQ:` lines and "Hz, dB" CSV curves.
- **Undo/redo** for everything. A whole drag counts as one step.
- **Light:** about 8 MB, a few percent of one core while the spectrum animates and none when hidden, with no runtime or .NET.

## Install

1. [Build this fork](#build-from-source) and keep `equinox.exe` and `eqx.exe` together. The upstream release has different features.
2. Run `equinox.exe` from your build. Review the device and configuration shown in the banner.
3. Choose **Install** to download Equalizer APO, or **Set up** to enable it on a device. Windows asks for approval and may restart audio. Equinox verifies the installer again after elevation. Cancelling leaves the previous configuration in place. If the device is already enabled, **Use equinox** backs up the old configuration and switches to Equinox.

That's it. On first launch equinox also turns on **Start with Windows**: it copies itself to `%LOCALAPPDATA%\equinox\` and starts a small tray agent at sign-in (no admin, no scheduled task). The EQ keeps working even when equinox isn't running, because Equalizer APO applies the last config.

To EQ more outputs or a microphone later, click **Choose devices…** (Output EQ page banner or Settings).

## Linux

On Linux equinox drives [Easy Effects](https://github.com/wwmm/easyeffects) instead of Equalizer APO. It writes your setup as an Easy Effects output preset named **Equinox — \<profile\>** and loads it, so the EQ applies to everything you play, and the spectrum reads what is playing from PipeWire/PulseAudio.

**Needs:** Easy Effects (Flatpak `com.github.wwmm.easyeffects` or a native install), `pactl` and `parec` (PipeWire's Pulse compatibility or PulseAudio).

```sh
packaging/linux/install.sh              # builds, installs to ~/.local, adds a launcher
packaging/linux/install.sh --uninstall  # removes it; settings in ~/.config/equinox stay
```

**What works:** profiles and setups, simple and parametric EQ, headphone corrections from AutoEq, microphone EQ, preamp, balance, the live spectrum, the `eqx` command line.

**What doesn't (Windows only):** per-device chains and automation rules, the tray agent, hotkeys, Rigol streaming, update checks. One sound is applied to the default output.

**Microphone EQ:** the **Microphone** tab (without Hear yourself and the measured check, which are Windows-only) writes an Easy Effects input preset named **Equinox Mic — \<profile\>** for your default microphone. Easy Effects processes one input at a time, so only that microphone's chain is live; switch the default source and the matching chain is used on the next change. Enable EQ on a microphone in the tab once; until then your own Easy Effects input preset is left alone. Apps must record from Easy Effects' *Easy Effects Source* (PipeWire usually makes it the default).

Notes: Easy Effects has 32 EQ bands, so very large profiles are cut to fit. equinox only writes its own preset file and never touches your other presets. Settings live in `~/.config/equinox`; the preset is in Easy Effects' data folder (Settings → Easy Effects shows the path and has **Reapply**).

## Using equinox

### Setups and presets

1. Choose **Output EQ** or **Input EQ**. In per-device mode, a device following **Default** edits the shared sound. Choose **Give it its own sound** to make a separate copy. **Follow Default** returns to the shared sound and keeps saved setups available.
2. Choose **+ New setup** and name it. The sidebar tracks the current setup as you edit. A preset is a starting point. Editing its curve creates a private copy. Explicit CLI edits with `-p` change the library preset and preserve saved setups.
3. Use **•••** for duplicate, rename, delete, import, and **Back up setup (.json)**. A setup backup includes the EQ, correction, strength, preamp, and balance. **EQ files → Export EQ (.txt)** is for sharing filters and preamp with other tools.
4. Toggle **Setups** in the title bar for more space. On smaller windows, scroll below the graph for correction, preamp, and balance. Tab to a fader or slider and adjust it with the arrow keys. Hold **Shift** for smaller steps. **Home** or a double-click resets it.

The status bar shows pending edits and save errors. Compatible edits from the tray, CLI and editor merge automatically. If two edits conflict, save a setup backup before choosing **Discard edits & reload**. Retry transient errors after fixing the reported problem. An unreadable `state.json` is left in place for recovery.

### The graph

| Do | To |
| --- | --- |
| Drag a node | Move the band's frequency and gain (hold **Shift** for fine control) |
| Scroll over a node | Change Q (bandwidth) |
| Double-click empty space | Add a peak band there |
| Right-click | Change the filter type, disable, reset or delete a band, or add one at the cursor |
| Arrow keys | Nudge the selected band: ←/→ 1/12 octave, ↑/↓ 0.5 dB (**Shift**: 1/48 octave, 0.1 dB) |
| **Delete** | Remove the selected band |
| **Ctrl+Z / Ctrl+Y** | Undo / redo |
| **Ctrl+B** | Bypass (level-matched) |

Curves: the **accent** line is the combined response you hear, **violet** is the headphone correction, and **white** is your own sound on top of it. Grey behind them is the live spectrum of the current output.

To change the graph, controls and tray icon color, open **Settings → Display → Accent**. The second swatch is **Grêmio blue** (`#0D80BF`).

### Auto, One sound and Per device

**Output EQ → Auto** follows the Windows default playback device. **Input EQ → Auto** follows the Windows default microphone. You can enable either one or both. The top row shows the current device and its saved setup. Pick a setup there or in the sidebar to remember it for that device. **Assign setups…** lets you configure other devices without switching to them.

- Input and output have separate setup lists, even for the same headset. An input with custom EQ keeps it until you choose a setup. **Input EQ → Manual** restores your previous microphone selection and per-mic assignments. Editing a shared setup updates every endpoint that uses it.
- When the default input changes, **Hear yourself** stops. Click it again to monitor the new input. If Windows has no default, Auto waits for one.

- Auto reuses a saved per-device assignment or a unique model match. Unmatched outputs start flat. **Flat · no setup** clears an assignment and stops future guesses for that endpoint.
- Windows identifies a USB headset or DAC. Several analog headphones plugged into one jack share a Windows endpoint. Pick the appropriate setup in the sidebar when swapping those headphones.
- Equalizer APO must be enabled on each input or output you want to process. Each assigned endpoint receives its own EQ, even when apps play through different devices. The editor and tray follow the Windows default. Automation rules targeting **Windows output** temporarily override that endpoint.
- Setup assignments survive reconnects and renames. Deleting a setup returns its assignments to flat. Editing a flat, unassigned device creates a new setup for it. To restore your previous manual configuration, switch back to one of these modes.

- **One sound:** a single chain on every output.
- **Per device:** each output can have its own chain (right-click a device chip → *Give it its own sound*). The rest follow **Default**. The ▸ marks the current Windows output; an amber dot means EQ isn't enabled on that device yet.

### Headphone correction

The correction is applied first, then your sound on top, so you can start from a neutral, measured base and still add the bass you like. **Strength** scales it: 100% is the full measured fix, lower keeps some of the original character, and above 100% exaggerates it. The index is checked for updates at every start and a profile is fetched fresh when you apply it; the saved copies are used when you're offline.

### Microphone

The **Input EQ** tab is the same editor pointed at an input. Pick a microphone chip (▸ marks the Windows default, an amber dot means EQ isn't enabled on it yet), click **Enable EQ here** once, and everything that records that microphone gets the result. The **INPUT EQ ON** button bypasses microphones only; outputs keep their own switch.

- **Find my microphone** opens the microphone library. A USB microphone that reports its model is offered automatically.
- **Presets** are voice shapes that sit on top of the correction: a high-pass against rumble, a cut in the muddy low mids, a lift for clarity.
- **Hear yourself** plays the microphone through your default output, after the EQ, with a level meter. The **Monitor** slider sets how loud. Use headphones, or the speakers feed back into the microphone.
- **Preamp** can also add gain here (up to +24 dB) for a quiet microphone. With **Auto** on, it only ever lowers the level enough that boosts can't clip.
- **Check that the EQ reaches the microphone** records the microphone raw and processed for three seconds and compares the two against your curve, so you know the EQ is in the signal instead of guessing by ear.

**"Equinox" in Audio enhancements.** Windows lists effect packs (Voice Clarity is one) in that box, and an effect pack is a signed driver package. equinox's has no driver code: it tells Windows to run Equalizer APO's processor and nothing else. It is installed in the same admin prompt as the EQ. Windows only installs signed packages, so your PC signs its own copy with a certificate made for that one job: it is trusted on this PC only (Trusted Root and Trusted Publishers, named *Equinox effect pack (this PC only)*) and its private key is deleted right after signing, so nothing else can ever be signed with it. The name reads *Equinox — <EQ name>* and follows your microphone's EQ without an admin prompt; Windows reads it when the audio service starts, so a new name shows after the next restart. To remove it: `pnputil /enum-drivers`, then `pnputil /delete-driver <oemNN.inf> /uninstall` for `equinox-ext.inf` and `equinox-fx.inf`, and delete the certificate.

**Windows Voice Clarity.** Since Windows 11 24H2, a microphone whose driver brings no effects of its own (nearly every USB microphone) gets Microsoft's Voice Clarity effect. Windows runs either that or the device's own effects, never both, and Equalizer APO is one of the device's own effects. So with Voice Clarity selected, Equalizer APO is installed and looks fine but is never loaded. equinox handles this: enabling EQ on a microphone selects **Equinox** for it (or **Device Default Effects** on older Windows), and if Windows later puts Voice Clarity back (an update, a new microphone), the app or tray agent switches it again and tells you. This restarts the microphone for about a second. To keep Voice Clarity instead, turn off **Settings → Sound → Keep Windows Voice Clarity off EQ'd microphones**; to get it back after removing the EQ, pick it under *Audio enhancements* in Windows Sound settings.

About the library: for headphones, AutoEq publishes lab measurements; nothing like that exists for microphones. The entries in [`library/mics.json`](library/mics.json) are approximated from each manufacturer's published frequency response chart, and say so in the app. Treat them as a starting point, set **Strength** by ear, and send a pull request if you have a real measurement: the app picks up changes to that file the next time it starts.

### Automation

The tray checks rules every second. If several rules change the same setting, the last matching rule wins. When a rule changes the curve, **Live EQ** shows its effect and **Edit saved** lets you adjust the underlying setup. A **RULE** label on the power button means automation controls bypass. Use **Turn off rule** in the banner to regain manual control.

### Command line

`eqx.exe` sits next to `equinox.exe` (and in `%LOCALAPPDATA%\equinox\` once start-with-Windows is on). **Settings → Command line → Add to PATH** lets you type `eqx` anywhere.

```text
eqx status [--json]                      what's applied where (default command)
eqx devices | profiles                   list outputs / profiles
eqx use <profile> [-d <device>]          switch profile; -d gives that device its own chain
eqx on | off | toggle                    EQ on / bypass
eqx mode global | per-device | auto       output mode
eqx mode auto --mic default              follow the default Windows microphone
eqx mode manual --mic default            restore manual input assignments
eqx setup use Voice --mic default        remember Voice for the current input in Auto
eqx setup unassign --mic default         keep this input flat in Auto
eqx setup use Studio -d headphones        remember Studio for this output in Auto
eqx setup unassign -d headphones          keep this output flat in Auto
eqx setup list                           list output setups (add --mic default for inputs)
eqx setup new Studio                     save the current sound and switch to it
eqx setup use Studio                     switch to a saved setup
eqx setup duplicate Studio               edit a separate copy
eqx setup rename Studio Desk             rename a setup
eqx setup export Desk -o Desk.setup.json back up a complete setup
eqx setup import Desk.setup.json         validate and import a backup
eqx curve [--saved]                      effective EQ or saved EQ before rules and bypass
eqx tone --bass 3 --air -1 [-p <name>]   simple-mode sliders (dB)
eqx band list|add|set|rm|clear           parametric bands: eqx band add pk 3000 -2.5 2
eqx preamp auto | <dB>                   eqx balance <dB>
eqx autoeq search <model>                eqx autoeq apply <model> [--pick N] [--strength 80]
eqx autoeq suggest | clear | refresh     eqx strength <percent>
eqx mic list                             input devices
eqx mic search [<model>]                 eqx mic apply <model> [-d <mic>] [--pick N] [--strength 80]
eqx mic suggest | clear | refresh        eqx mic monitor [-d <mic>] [--volume 100]   hear yourself
eqx mic check [-d <mic>]                 measure whether the EQ is in the microphone's signal
eqx mic fix [-d <mic>]                   switch off Windows Voice Clarity when it replaces the EQ
eqx <any command> --mic <mic>            act on a microphone: eqx use "voice clarity" --mic default
eqx profile new|copy|rename|rm           eqx import <file> [--correction]    eqx export [-o file]
eqx rules [list|enable|disable|rm]       eqx agent start|stop|status
eqx apo install                          download + install Equalizer APO, enable the default output
eqx apo enable|disable <device>...       turn EQ on/off for outputs or microphones (one admin prompt, verified)
eqx apo status|hook|release|selector     eqx startup on|off    eqx curve    eqx open
eqx update [--check]                     check for an upstream release
```

Devices (`-d`) match by part of the name (`-d headphones`), GUID or `default`. `-d all` targets the global chain. `--mic` takes a microphone the same way and makes any command act on it: `eqx tone --bass 2 --mic solocast`, `eqx off --mic default`, `eqx curve --mic default`.

```console
> eqx autoeq apply hd 600 --strength 85
Sennheiser HD 600 (oratory1990) → all devices, 10 filters

> eqx curve
 +10 dB
        ●●●●●●●●●
        │││││││││●●●
        ││││││││││││●●                                       ●
   0 dB ··················●●●●●●●●●●●●●●●●●●●●·●●●●●●●··●●●●····●·······
                                              ●       ●●         ●││││││
                                                                    ●●●●
 -10 dB
        20     50     100   200     500    1k    2k      5k     10k   20k
        preamp -9.1 dB   peak +9.0 dB
```

## How it works

```text
equinox.exe / eqx.exe ──► %APPDATA%\equinox\state.json   (profiles, devices, rules, settings)
          │
          └─ renders ──► C:\Program Files\EqualizerAPO\config\equinox.txt
                              ▲ included by config.txt
                         Equalizer APO (inside Windows audio) re-reads it instantly
```

- **Processing:** Equalizer APO's biquad filters at the device's sample rate. equinox computes the same filters at 48 kHz for the graph and the anti-clipping preamp.
- **Per device:** `Device:` sections keyed by endpoint GUID. Devices that follow Default share one section.
- **Microphones:** Equalizer APO loads the same file for inputs. Outputs are written under `Stage: post-mix` and each microphone under `Stage: capture` with its own `Device:` line, so neither side's filters reach the other.
- **Device setup:** the same registry layout as Equalizer APO's Device Selector (originals backed up under `HKLM\SOFTWARE\EqualizerAPO\Child APOs`), followed by an audio service restart and a check over Equalizer APO's test pipe. This runs in an elevated helper (`equinox.exe --apo-setup`), so the app itself never needs admin.
- **Sync:** the app, `eqx` and the tray agent all edit `state.json` and watch it, so a change in one shows up in the others within half a second.
- **Spectrum:** WASAPI loopback on the default output (or shared-mode capture of the microphone) with a 4096-point FFT. Nothing is recorded or stored.
- **Hear yourself:** event-driven shared-mode capture of the microphone, which Windows delivers after the endpoint's effects, written straight to the default output with a short queue. It only runs while the button is on and the Input EQ tab is open.
- **Libraries:** the AutoEq index and `library/mics.json` are fetched with a conditional request at every start (an unchanged list costs one round trip). The microphone library is also built into the exe, so it works before the first download.
- **Voice Clarity:** the selected enhancement is an endpoint property. equinox sets it to the device's own effects through the audio service (the route Windows Settings uses, so no admin rights), then switches the endpoint off and on so Windows rebuilds its effect chain.
- **Measuring:** Windows can open a microphone "raw", skipping its effects. The check records the raw and the normal stream together and compares them band by band with the curve the config asks for.
- **Version checks.** The app and CLI can report a newer upstream release. Build this fork again to pick up source changes.

## Troubleshooting

| Symptom | Fix |
| --- | --- |
| Banner: *EQ isn't enabled on …* | Click **Enable EQ here** and approve the prompt. If a device reports "not confirmed", restart Windows once. |
| Banner: *Equalizer APO isn't loading equinox* | Click **Use equinox**. Your old `config.txt` is saved as `config.before-equinox.txt`. |
| Another EQ app is also active | Settings → Equalizer APO lists other lines in `config.txt`. **Use equinox** replaces them; **Restore previous config** brings them back. |
| No change on Bluetooth headphones | Windows creates separate *Headphones* and *Headset (Hands-Free)* outputs. Enable EQ on the one you play through. |
| Microphone EQ does nothing at all | Click **Check that the EQ reaches the microphone**. If it says no, Windows Voice Clarity is the usual cause: click **Turn it off** in the banner, or run `eqx mic fix`. |
| Microphone EQ does nothing in one app | The app may open the microphone in exclusive or "raw" mode, which skips Windows effects. Turn that option off in the app. **Hear yourself** always shows what normal apps receive. |
| **Hear yourself** is silent | Windows may be blocking desktop apps from the microphone: Settings → Privacy & security → Microphone. |
| My microphone isn't in the library | An XLR microphone shows up as its audio interface, so search for the model by name. If it's missing, use a generic starting point or shape it by ear with a preset. |
| A device misbehaves after enabling | Switch it off in **Choose devices…** (or `eqx apo disable <device>`); the driver's original effects are restored. Equalizer APO's own Device Selector is linked there too, for its troubleshooting options. |
| Hotkeys don't work | Another app owns the combination, or hotkeys are off in Settings. The tray agent must be running (`eqx agent start`). |

## Uninstall

1. In equinox: switch your outputs off in **Choose devices…**, then Settings → turn off **Start with Windows** → **Equalizer APO → Restore previous config**. From a terminal: `eqx apo disable <device>`, `eqx startup off`, `eqx apo release`.
2. Delete `%LOCALAPPDATA%\equinox\` (installed copy) and `%APPDATA%\equinox\` (settings and library caches).
3. Uninstall Equalizer APO from Windows settings if you no longer need it.

## Build from source

On Linux: `cargo build --release` (needs a recent Rust and the usual X11/Wayland libraries); see [Linux](#linux) to install.

On Windows, run these commands in this checkout.

```powershell
cargo test --locked
cargo build --release --locked      # target\release\equinox.exe and eqx.exe
```

The automated UI tests run without starting audio workers. CLI tests set both `EQUINOX_HOME` and `EQUINOX_APO_CONFIG` to temporary directories. The two ignored tests inspect local device registration and download the installer for verification.

You need [Rust](https://rustup.rs) and the MSVC build tools (*Desktop development with C++*, or just *MSVC* and the *Windows SDK*). `rust-toolchain.toml` picks the right toolchain automatically and Cargo fetches every dependency. The C runtime is linked statically, so the exes run on a clean Windows install. Every push is built and tested by [GitHub Actions](.github/workflows/build.yml), and the release exes are attached by the same workflow.

## License

**[CC BY-NC 4.0](LICENSE)**. You're free to use, share, modify and build on equinox, as long as you:

- **credit** Visiuun and link back to this repository, and
- **don't use it commercially** (no selling it, bundling it in paid products, or using it for paid services).

For commercial licensing, open an issue.

## Credits

Created by [Visiuun](https://github.com/visiuun).

Audio processing by [Equalizer APO](https://sourceforge.net/projects/equalizerapo/) (Jonas Thedering). Headphone measurements and EQ from [AutoEq](https://github.com/jaakkopasanen/AutoEq) (Jaakko Pasanen) and its measurement sources. Both are separate projects with their own licenses; equinox downloads them from their official sources and doesn't redistribute them. The microphone library is equinox's own.
