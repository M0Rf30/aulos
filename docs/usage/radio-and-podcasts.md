# Radio and podcasts

- **Internet radio**: search the [radio-browser.info](https://www.radio-browser.info) directory by name, tag or country, or browse the most-clicked and most-voted stations. The title of the song currently playing is read from the stream. PLS/M3U links are supported (also when the address has no file extension), and dropped streams reconnect automatically. The station directory (radio-browser) is reached through several mirror servers and the one that answers is remembered; playing a station is reported to the directory so its popularity ranking stays meaningful.
- **Podcasts**: find shows through the iTunes directory or subscribe to any RSS/Atom feed (`feed://`, `itpc://` and `pcast://` links work too). "Refresh all" updates a few shows at a time. Episodes can be streamed or downloaded for offline listening. Refreshing asks the feed server whether anything changed (ETag / Last-Modified), so unchanged shows cost almost no bandwidth, and a feed that announces a new address (`itunes:new-feed-url`) is followed. An interrupted download is resumed where it stopped the next time you download that episode.

Back to the [documentation index](../README.md).
