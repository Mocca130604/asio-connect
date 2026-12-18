# SoundLink ASIO

> **A modern, Windows 11–ready ASIO Link Pro replacement built in Rust.**  
> Play guitar through your DAW / Amp Sim at ultra-low latency while listening to YouTube backing tracks simultaneously on your audio interface (e.g., **Dolphin Sound MK3**) — **100% User-Mode** (no unsigned kernel drivers, fully compatible with Windows 11 Memory Integrity).

![SoundLink ASIO UI Reference](docs/ui-reference.svg)

## Why SoundLink ASIO?
- **No More Exclusive Lock:** Keep ASIO4ALL / Exclusive low-latency performance for your guitar while mixing YouTube/Chrome audio straight into your headphones.
- **Windows 11 Memory Integrity Compatible:** Unlike legacy ASIO Link Pro (`ASIOVADPro.sys` blocked by `CM_PROB_UNSIGNED_DRIVER`), SoundLink ASIO runs entirely in user-mode using a Rust COM ASIO driver + Windows 11 Process Loopback / VB-Cable.
- **Studio-Grade Modern UI:** Clean dark mixer with real-time VU meters, visual signal routing, and **1-Click Presets** (*Guitar + YouTube*, *Recording Only*, *Live Stream OBS*).

## Documentation & UI Prototype
- **Development Plan:** [docs/DEVELOPMENT_PLAN.md](docs/DEVELOPMENT_PLAN.md)
- **Interactive UI Prototype:** Open [docs/ui-reference.html](docs/ui-reference.html) in your browser to test the faders, meters, and presets.

## Project Status
Currently in **Planning & Architecture** phase. See the full phased roadmap in [docs/DEVELOPMENT_PLAN.md](docs/DEVELOPMENT_PLAN.md).

## License
MIT
