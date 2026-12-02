# App icon source

`icon.svg` is the source. To regenerate every size after editing it:

```bash
cd src-tauri/icons/source
"/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" --headless=new --disable-gpu \
  --hide-scrollbars --default-background-color=00000000 --window-size=1024,1024 \
  --screenshot="$PWD/icon.png" "file://$PWD/render.html"
cd ../../.. && npx tauri icon src-tauri/icons/source/icon.png
```

The design: a tree drawn as a revision graph — a cream trunk with green and
amber branches growing from it, each ending in a commit.
