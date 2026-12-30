# Sounds

- `finished.wav`: G4, C5. An agent finished its turn.
- `needs-you.wav`: G4, C5, D5. An agent asked something.

`generate.go` makes both. Run it in this directory:

```sh
go run generate.go
```

On amd64 it gives the same bytes every time. Another processor can round a
sample differently.
