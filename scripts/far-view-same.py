"""How much two pictures of the same look differ, by distance (#790 step 1, throwaway).

usage: python scripts/far-view-same.py A.png B.png noon-distance.png

Use it to check a picture that did not load in full against one that did: where the mean difference
is near 0, what is missing does not show. noon-distance.png is 20 m a grey step, 255 sky, and holds
no more than about 5 km, so the last band is everything from 4 km to the horizon.
"""
import sys

from PIL import Image, ImageChops

BANDS = (("400 m-1 km", 20, 50), ("1-2 km", 50, 100), ("2-4 km", 100, 200), ("4 km+", 200, 255))

first, second, distances = sys.argv[1:4]
a, b = (Image.open(path).convert("L") for path in (first, second))
map_ = Image.open(distances).convert("L").resize(a.size, Image.NEAREST)
difference = ImageChops.difference(a, b)
for name, low, high in BANDS:
    mask = map_.point(lambda v: 255 if low <= v < high else 0)
    if mask.histogram()[255]:
        histogram = difference.histogram(mask=mask)
        count = sum(histogram)
        mean = sum(i * c for i, c in enumerate(histogram)) / count
        print(f"{name}: mean difference {mean:.2f}, pixels differing by more than 24: {sum(histogram[25:]) / count:.1%}")
