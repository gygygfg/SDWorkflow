# Vendored ComfyUI

- Upstream: https://github.com/comfyanonymous/ComfyUI
- Version: 0.45.0
- Vendored for SDWorkflow's built-in local generation backend.
- License: GPL-3.0 (see LICENSE). It runs as a separate process behind the
  ComfyUI HTTP API; SDWorkflow talks to it over 127.0.0.1:8188.

Do not commit `venv/`, `models/`, `input/`, `output/`, `user/` — they stay local.
