# Send and observe payloads with `FakeHost`

A typed clientbound token's `send`, and every group send, now reaches the fake host
instead of panicking: `PayloadTokensHost` answers from the installed load (so a token
this load's registrar did not hand out is `StaleToken`), and `PayloadsBackendMut` /
`PayloadsServerHost` record each entry in `FakeHost::payloads` as a `FakePayload`
(`player`, `id`, `bytes`) and answer `Queued` or the accepted count.

A `PlayerRef` the fake no longer has online answers `StaleEpoch` and records nothing,
a bundle records its entries in bundle order, and the recorder publishes at root
commit, so an aborted transaction leaves no send behind.
