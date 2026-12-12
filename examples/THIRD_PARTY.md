# Third-party code in the examples

Manchego and the examples are under the MIT license in [LICENSE](../LICENSE), except for the code
below and the music listed under [Music, all rights reserved](#music-all-rights-reserved). Each
piece of code keeps its own license, given in full here. Most of it is heavily minimized and
changed from the original.

| Code | Author | License | Used in |
|---|---|---|---|
| [Hash without Sine](https://www.shadertoy.com/view/4djSRW) | David Hoskins | MIT | `feenikslintu/src/wgsl/common.wgsl`, `incendium/src/wgsl/common.wgsl`, `knits_n_sips/src/common.glsl`, `newton_protocol/src/scene.glsl`, `virgo_1302/src/common.glsl` |
| [Quadratic Bezier distance](https://www.shadertoy.com/view/ldj3Wh) | Inigo Quilez | MIT | `knits_n_sips/src/scene.glsl` (`fBezier`) |
| [SoundBox](https://github.com/mbitsnbites/soundbox) player (`player-small.js`) | Marcus Geelnard | zlib/libpng | `core_critical/src/intro.js`, `newton_protocol/src/intro.js`, `virgo_1302/src/intro.js` |
| Sonant Live player (js-sonant) | Marcus Geelnard | zlib/libpng | `highway_4k/src/intro.js` |

The music players in these intros are altered versions of the originals: minimized, with
everything the intro doesn't need removed.


## Music, all rights reserved

The songs in these two intros are not under the MIT license or any other license.
All rights are reserved by their authors: don't reuse them without asking.

| Song | Author | Used in |
|---|---|---|
| Core Critical | Valtteri (HBC) | the song data in `core_critical/src/intro.js` |
| Highway 4k | King Thrill (Tekotuotanto) | the song data in `highway_4k/src/intro.js` |

The music in the other intros is under the MIT license with the rest of the examples.


## Hash without Sine (MIT)

```
Copyright (c)2014 David Hoskins.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```


## Quadratic Bezier distance (MIT)

```
The MIT License
Copyright © 2013 Inigo Quilez

Permission is hereby granted, free of charge, to any person obtaining a copy of
this software and associated documentation files (the "Software"), to deal in
the Software without restriction, including without limitation the rights to
use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies
of the Software, and to permit persons to whom the Software is furnished to do
so, subject to the following conditions: The above copyright notice and this
permission notice shall be included in all copies or substantial portions of
the Software. THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO
EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR
OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.
```


## SoundBox player and Sonant Live player (zlib/libpng)

```
Copyright (c) 2011-2013 Marcus Geelnard

This software is provided 'as-is', without any express or implied
warranty. In no event will the authors be held liable for any damages
arising from the use of this software.

Permission is granted to anyone to use this software for any purpose,
including commercial applications, and to alter it and redistribute it
freely, subject to the following restrictions:

1. The origin of this software must not be misrepresented; you must not
   claim that you wrote the original software. If you use this software
   in a product, an acknowledgment in the product documentation would be
   appreciated but is not required.

2. Altered source versions must be plainly marked as such, and must not be
   misrepresented as being the original software.

3. This notice may not be removed or altered from any source
   distribution.
```
