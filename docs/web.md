# Margen Web

In Phase 3, a GitHub Action will compile the Rune app to WebAssembly and publish the static files to GitHub Pages. The app reads and writes notes and progress in the user's private repository through GitHub's API. Pages does not serve those files. IndexedDB caches data to start faster and handle short interruptions.

## Initial scope

- Prioritize reading, search, and review. On narrow screens, show one panel at a time with touch-friendly rating controls. Editing is planned without initial optimization for touch keyboards.
- Do not open local folders or depend on a keyring or global shortcuts. Test network interruptions. The browser cache does not provide the same guarantees as a persistent desktop vault.
- The [PRD](prd.md) sets WebGPU as the initial requirement. The [Rune web guide](https://github.com/anomalyco/rune/blob/3592b1e33c4ffd62162c47ad71128a3109956df9/WEB.md) documents WebGL2 and CPU rendering in certain configurations. Evaluate them with the pinned revision before extending Margen's support. Show a clear message if no supported backend is available.

## Pairing

Pages is not an OAuth backend. The [GitHub REST API supports CORS](https://docs.github.com/en/rest/using-the-rest-api/using-cors-and-jsonp-to-make-cross-origin-requests), but that does not mean the browser can finish the desktop OAuth exchange at the authentication endpoint.

- **From desktop:** the PRD proposes a QR code that opens Margen Web with the credential in the URL fragment. The browser does not send that fragment to Pages, but anyone who sees the QR code or can run code on the page may read the token. Remove the fragment as soon as the app consumes it, before loading external resources. Verify credential scope before enabling pairing: never transfer a desktop token automatically if it grants access beyond the vault repository.
- **Manual token:** allow users to paste a fine-grained token scoped to the vault repository with Contents read and write access. Do not send it to Pages or expose it in telemetry, logs, or errors.
- The PRD calls for storing the credential locally in the browser. This is not equivalent to a system keyring. Signing out must remove the credential. Decide which cached data may remain on a shared device.

## Build and verification

Follow the [web guide for the workspace's pinned Rune revision](../.agents/skills/margen-rune/SKILL.md#verify-changes). Generate the JavaScript bindings with a `wasm-bindgen-cli` version matching the build dependency. Publish the full output directory, including `snippets/` if generated. Test the project subpath on Pages, not only the root of a local server.

Use a real browser to pair a test vault, open a note, search, and review on a narrow screen. Confirm the review reaches desktop, the token is gone from the URL after pairing, and the remote vault cannot be reopened after sign-out without reauthenticating.
