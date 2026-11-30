# Install the SpeedPull extension (development build)

Start the SpeedPull app once first: on every start it registers the native host for Chrome, Edge, Brave and
Firefox (current Windows user, no admin).

Build the folders (only needed after code changes):

```powershell
pnpm --dir extension install
pnpm --dir extension build
```

## Chrome, Edge, Brave

1. Open `chrome://extensions` (Edge: `edge://extensions`, Brave: `brave://extensions`).
2. Turn on **Developer mode** (top right).
3. Click **Load unpacked** and choose `N:\speedpull\extension\dist\chromium`.
4. The id must be `gjgikeaencpcbahdaemmeagemkkepfih` — the native host only accepts this id.

## Firefox

1. Open `about:debugging#/runtime/this-firefox`.
2. Click **Load Temporary Add-on…** and choose `N:\speedpull\extension\dist\firefox\manifest.json`.
3. Firefox asks for "Access your data for all websites" the first time: allow it (needed to read the cookies of a
   download). Temporary add-ons are removed when Firefox closes.

## Check

- Click the SpeedPull toolbar button: it should say **app connected**.
- Download any file bigger than 5 MB: it appears in SpeedPull and disappears from the browser's download list.
- Close SpeedPull and download again: SpeedPull starts by itself (in the tray) and takes the file.
