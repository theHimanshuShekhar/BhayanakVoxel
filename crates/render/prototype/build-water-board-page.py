"""Builds the water look board page (#374) from the template and the prototype's renderer.

    python3 build-water-board-page.py STILLS_DIR OUT_HTML

STILLS_DIR holds manifest.json and the stills, which never enter the repo. The page loads them
as `stills/<file>`, so publish them beside OUT_HTML under that path.
"""
import json
import pathlib
import sys

here = pathlib.Path(__file__).parent
stills_dir, out = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
proto = (here / "water-board-prototype.html").read_text()
start = proto.index("<!-- WATER RENDERER START")
end = proto.index("<!-- WATER RENDERER END -->") + len("<!-- WATER RENDERER END -->")
renderer = proto[start:end]
stills = json.loads((stills_dir / "manifest.json").read_text())
keep = ("id", "file", "title", "source", "link", "body", "light", "note")
stills = [{k: s[k] for k in keep} for s in stills]
page = (here / "water-board-page.template.html").read_text()
page = page.replace("/*STILLS_JSON*/[]", json.dumps(stills, ensure_ascii=False).replace("</", "<\\/"))
page = page.replace("/*RENDERER_BLOCK*/", renderer)
out.write_text(page)
print(f"{out}: {len(page)} bytes, {len(stills)} stills")
