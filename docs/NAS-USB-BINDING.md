# NasSimHub USB binding protocol

The USB gadget's existing ACM maintenance interface accepts `RSHUSB1 NAS ` followed by one JSON object and a line feed. Core accepts the relay only from the root maintenance service using Unix peer credentials. Network listeners do not expose this protocol.

- `{"op":"info"}` reads the device Ed25519 public key, binding generation and current NAS public key. The initial generation is zero and there is no NAS key.
- `{"op":"bind","proof":{...}}` binds the NAS key presented by the physically connected host. The proof contains `device_key`, `generation`, `nas_key`, a 32-byte random `nonce` and a 64-byte Ed25519 `signature`. Keys, nonce and signature use lowercase hex. Signing the current generation prevents applying a stale selection after a different NAS changes the binding. Repeating a successful claim for the current NAS and generation leaves the generation unchanged.
- `{"op":"verify","proof":{...}}` authenticates the current NAS and reads SIM line status. The reply signature covers the supplied nonce, the device key, the NAS key, the active generation and the status. A replaced NAS's proof is rejected, even if it learns the new generation.

The signed bytes consist of ASCII `RustSimHub.UsbNas.v1` with a NUL terminator, the one-byte operation, 32 raw device-key bytes, the four-byte unsigned big-endian generation, 32 raw NAS-key bytes and 32 raw nonce bytes. The operation is `01` for bind and `02` for verify. The reply sets bit `80`, signs the resulting generation and appends the ASCII status for verification replies. Bind and verify require the NAS to prove possession of its key even though no human code is entered.

The reply envelope is `{ "ok": true, "reply": { "protocol": 1, "device_key": ..., "generation": ..., "nas_key": ... } }`. Successful bind and verify include `signature`. Only verify includes `status` (`ready`, `absent`, `locked`, `observing`, `unavailable`). A rejected request returns `{ "ok": false, "error": ... }`. A transport failure after sending a bind leaves the result uncertain. Read the current binding and verify it before making another change.

This entry point gives the NAS a dedicated USB binding and read access to the SIM line status. Normal web, Bluetooth, legacy NAS and call permissions keep their own identities and are unaffected by this binding operation.
