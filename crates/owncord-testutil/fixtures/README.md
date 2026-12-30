# Recordings for tests

`owncord_testutil::recording` reads them: 48 kHz, mono, 16-bit PCM behind a
44-byte WAV header. Both are the files of the current client
(`Client/tests/fixtures/audio` in J3vb/OwnCord), made from CC0 (public domain)
files of Wikimedia Commons:

- `mouse-click.wav`: the first 60 ms of
  [Computer Mouse Click.wav](https://commons.wikimedia.org/wiki/File:Computer_Mouse_Click.wav)
  by FlowgerWikiCommons, the click and its tail.
- `speech.wav`: the first second of
  [Larynx-HiFi-GAN speech sample.wav](https://commons.wikimedia.org/wiki/File:Larynx-HiFi-GAN_speech_sample.wav),
  a synthetic voice, scaled by 0.3 to the level of a microphone.
