var gl, mCanvas;
var finalBuffer, shaderProgram, postProgram, buffer, texture;
var mWaveWords = 44100 * 2 * 164;

var mChnBufWork = new Int32Array(mWaveWords),
	mMixBufWork = new Int32Array(mWaveWords);

function oscillators(type, value) {
	return type == 0 ? Math.sin(value * 6.28318) : (value % 1) - .5;
}

function getnotefreq(n){
	return Math.pow(1.059463094, n - 128) / 256;
}

// Optimized Sonant Live player
function generateMusic(instr) {
	var panFreq = 1 / (4594 << 8);
	for(var b = 0; b < mWaveWords; b++) mChnBufWork[b] = 0;
	var currentpos = 0;
	for(var p = 0; p < 48; ++p) {
		var cp = instr[11][p];
		for(var row = 0;row < 32; ++row) {
			if(cp) {
				var n = instr[12][cp - 1][row];
				if(n) {
					var c1 = 0, c2 = 0;
					var o1t = getnotefreq(n + (7 - 8) * 12);
					var o2t = getnotefreq(n + (instr[2] - 8) * 12) * (1 + .0008 * 16);

					for (var j = instr[5] + instr[6] + instr[7] - 1; j >= 0; --j) {
						var k = j + currentpos;
						// Envelope
						var e = 1;
						if(j < instr[5])
							e = j / instr[5];
						else if(j >= instr[5] + instr[6])
							e -= (j - instr[5] - instr[6]) / instr[7];
						// Oscillator 1
						var t = o1t;
						if(instr[0]) t *= e * e;
						c1 += t;
						var rsample = oscillators(instr[1],c1) * 255;
						// Oscillator 2
						t = o2t;
						if(instr[3]) t *= e * e;
						c2 += t;
						rsample += oscillators(instr[4],c2) * 193;
						rsample *= (e / 255) * 10 * instr[8];
						// Add to channel buffer
						mChnBufWork[k*2] += rsample;
						mChnBufWork[k*2+1] += rsample;
					}
				}
			}
			currentpos += 4594;
		}
	}

	var p = ((instr[9] * 4594) >> 1) * 2;
	var t = instr[10] / 255;
	
	for(var b = 0; b < mWaveWords - p; b += 2) {
		var k = b + p;
		mChnBufWork[k] += mChnBufWork[b+1] * t;
		mChnBufWork[k+1] += mChnBufWork[b] * t;
	}

	for(var b = 0; b < mWaveWords; b++) mMixBufWork[b] += mChnBufWork[b];
};

function createAudio() {
	// This creates wav header
	var wave = atob("UklGRjhuuQFXQVZFZm10IBAAAAABAAIARKwAABCxAgAEABAAZGF0YRRuuQE=");
	for (var b = 0; b < mWaveWords; b++)
		// Here we are reusing String.fromCharCode used by jsexe to unpack png
		//wave += S(mMixBufWork[b] & 255, (mMixBufWork[b] >> 8) & 255);
		wave += String.fromCharCode(mMixBufWork[b] & 255, (mMixBufWork[b] >> 8) & 255);
	return new Audio("data:audio/wav;base64," + btoa(wave)); // This line crashes Chrome and Opera
};

// Here is the actual song data, music uses 5 different instruments
generateMusic([0,1,7,0,0,0,1075,4611,192,4,61,[1,1,1,1,1,1,1,1,2,2,2,3,2,2,2,3,2,2,2,3,2,2,2,2,2,3,2
,2,2,3,1,1,1,3,2,2,2,3,2,2,3,3,2,2,2,3,1,1],[[144,132,132,132,0,132,132,132,132,0,0,0,0,0,0,0,0,0,0,
0,0,0,0,0,0,0,0,0,130,130,130,130],[168,0,132,132,0,132,132,132,132,0,132,132,0,132,132,132,144,0,
132,132,0,132,132,132,132,0,132,132,0,132,132,132],[168,0,128,128,0,128,128,128,128,0,128,128,0,128,
128,128,149,0,130,130,0,130,130,130,130,0,142,130,0,130,156,130]]]);
generateMusic([0,1,8,0,1,0,2193,4611,127,4,61,[0,0,0,0,0,0,0,0,0,0,0,0,1,1,1,2,1,1,1,2,0,0,0,0,0,0,1
,1,1,2,1,1,1,2,1,1,1,2,1,1,2,2,0,0,0,0,0,0],[[156,0,0,156,0,0,158,0,156,0,0,156,0,0,159,0,156,0,0,
156,0,0,161,0,156,0,154,0,156,0,163,0],[152,0,0,152,0,0,159,0,152,0,0,152,0,0,154,0,154,0,0,154,0,0,
156,0,156,0,154,0,156,0,166,0]]]);
generateMusic([1,0,7,1,0,0,2193,11102,196,0,0,[1,1,1,1,1,1,1,1,1,1,1,0,1,1,1,1,1,1,1,1,0,0,1,1,1,1,1
,1,1,1,1,1,1,0,1,1,1,1,1,1,1,1,0,1,1,1,0,0],[[132,0,0,0,132,0,0,0,132,0,0,0,132,0,0,0,132,0,0,0,132,
0,0,0,132,0,0,0,132,0,0,0]]]);
generateMusic([1,1,6,1,0,0,1075,4298,255,4,63,[0,0,0,0,0,0,0,0,0,0,0,1,1,1,1,1,1,1,1,1,1,1,0,0,0,1,1
,1,1,1,0,0,0,1,1,1,1,1,1,1,1,1,1,1,1,0,0,0],[[0,0,0,0,156,0,0,0,0,0,0,0,156,0,0,0,0,0,0,0,156,0,0,0,
0,0,0,0,156,0,0,156]]]);
generateMusic([0,0,1,7,0,1,14824,47416,50525,67,4,63,[0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,1,1,0,
0,0,0,1,1,1,2,0,0,1,2,1,1,1,2,1,1,2,2,1,0,0,2,1,0],[[156,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0
,0,0,0,0,0,0,0,0,0],[168,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,166,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0]]]);

var audio = createAudio();

// Generate route which the bikes drive along
var route = [-1,0];
var xx = -1, y = 0, xd = 1, yd = 0, temp = 0;
for (var i = 0; i<250; i++) {
	var r = (xx*xx*7+y*y*3) % 10;
	if (r > 7) {
		// Turn left
		temp = xd;
		xd = yd;
		yd = temp;
	}	
	if (r < 1) {
		// Turn right
		temp = xd;
		xd = -yd;
		yd = temp;
	}
	xx += xd;
	y += yd;
	route.push(xx);
	route.push(y);
}

var getPositionSimple= function(time, axis) {
	var step = Math.floor(time);
	return route[step*2+axis] * (1-time+step) + route[step*2+2+axis] * (time-step);
}

var normalDistribution = function(value) {
	return (1. + Math.cos(value)) / 3.14159 * 2.;
}

// Interpolate 500 points along the route weighted with normal distribution to create smooth turns
var getPositionIntepolated= function(spread, time, axis) {
	var total = 0.;
	var n = 250;
	for(var i = -n; i < n; i++)
		total += getPositionSimple(time + (spread * i)/n, axis) * normalDistribution(i*.01);
	return total/394.5;
}

// Calculate position, direction and curvature. Curvature is used for tilting bikes and camera
var getPosition3= function(time, corner) {
	var pos1ax = getPositionIntepolated(corner, time, 0);
	var pos1ay = getPositionIntepolated(corner, time, 1);
	var pos1bx = getPositionIntepolated(corner, time+.2, 0);
	var pos1by = getPositionIntepolated(corner, time+.2, 1);
	var dirAx = pos1bx - pos1ax;
	var dirAy = pos1by - pos1ay;
	var pos1bx = getPositionIntepolated(corner, time+.4, 0) - pos1bx;
	var pos1by = getPositionIntepolated(corner, time+.4, 1) - pos1by;
	return [pos1ax, pos1ay, dirAx, dirAy,
		-Math.atan2(dirAx*pos1by - dirAy*pos1bx, dirAx*pos1bx + dirAy*pos1by)]
}

// Create canvas, some space could be possibly saved by creating part of this in HTML
mCanvas = document.createElement("canvas");
document.body.appendChild(mCanvas);
document.body.style.overflow = "hidden";
mCanvas.style.cursor = "none";
mCanvas.style.position = "fixed";
mCanvas.style.left = mCanvas.style.top = 0;
mCanvas.width = 1280;
mCanvas.height = 720;

gl = mCanvas.getContext('webgl');
// Short aliases for the context's methods: the build writes the alias loop here and renames
// the calls that are safe with it (manchego.yaml webgl_aliases)
CODE_WEBGL_ALIASES;

// Inside with (gl) the context's methods are called bare: the WEBGL magic comment marks each
// call on gl, which the build writes as its alias or its full name. The gl.CONSTANT names become
// numbers (js_minify).
with (gl) {
	// Initialize textures and framebuffers, we need somewhere to store preliminary result that is
	// sent to post processing for bloom and chromatic aberration

	finalBuffer = /*@WEBGL*/.createBuffer();
	buffer = /*@WEBGL*/.createFramebuffer();
	/*@WEBGL*/.bindFramebuffer(gl.FRAMEBUFFER, buffer);

	texture = /*@WEBGL*/.createTexture();
	/*@WEBGL*/.bindTexture(gl.TEXTURE_2D, texture);
	/*@WEBGL*/.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
	/*@WEBGL*/.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
	/*@WEBGL*/.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
	/*@WEBGL*/.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
	/*@WEBGL_GET_EXTENSION OES_texture_float*/ // Variants of gl.getExtension("OES_texture_float")
	/*@WEBGL*/.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1280, 720, 0, gl.RGBA, gl.FLOAT, null);
	/*@WEBGL*/.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, texture, 0);

	var s1= /*@WEBGL*/.createShader(gl.FRAGMENT_SHADER);
	var s3= /*@WEBGL*/.createShader(gl.FRAGMENT_SHADER);
	var s2= /*@WEBGL*/.createShader(gl.VERTEX_SHADER);

	// Fragment shader: Renderer, scene.glsl
	/*@WEBGL*/.shaderSource(s1, `CODE_SCENE`);
	// Fragment shader: Post effects, post.glsl
	/*@WEBGL*/.shaderSource(s3, `CODE_POST`);
	// Vertex shader
	/*@WEBGL*/.shaderSource(s2, "attribute vec4 p;void main(){gl_Position=p;}");
		
	/*@WEBGL*/.compileShader(s1);
	/*@WEBGL*/.compileShader(s3);
	/*@WEBGL*/.compileShader(s2);

	shaderProgram = /*@WEBGL*/.createProgram();
	postProgram = /*@WEBGL*/.createProgram();

	/*@WEBGL*/.attachShader(shaderProgram, s1);
	/*@WEBGL*/.attachShader(shaderProgram, s2);
	/*@WEBGL*/.attachShader(postProgram, s3);
	/*@WEBGL*/.attachShader(postProgram, s2);

	/*@WEBGL*/.linkProgram(shaderProgram);
	/*@WEBGL*/.linkProgram(postProgram);

	/*@WEBGL*/.bindBuffer(gl.ARRAY_BUFFER, finalBuffer);
	/*@WEBGL_BUFFER_DATA*/ // Variants of gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([1,1,1,-3,-3,1]), gl.STATIC_DRAW)
	/*@WEBGL*/.enableVertexAttribArray(0);
	/*@WEBGL_VERTEX_ATTRIB_POINTER*/ // Variants of gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0)

	// Browsers start audio only after a user gesture: the intro starts on the first click
	onclick = () => audio.play();

	setInterval(function() {
		// Calculate bike and camera positions
		var time = audio.currentTime*.4;
		var pos1 = getPosition3(time+5.5, .2); // Bike 1
		var pos2 = getPosition3(time+5.35 + Math.sin(time*.4) * .1, .2); // Bike 2
		var pos3 = getPosition3(time+5.15+Math.sin(time*.5)*.1, .75); // Camera
		
		// Draw scene
		/*@WEBGL*/.bindFramebuffer(gl.FRAMEBUFFER, buffer);
		/*@WEBGL*/.useProgram(shaderProgram);
		/*@WEBGL*/.bindBuffer(gl.ARRAY_BUFFER, finalBuffer);
		/*@WEBGL*/.uniform2fv(/*@WEBGL*/.getUniformLocation(shaderProgram, `X`),
			[pos1[0], pos1[1], pos1[2], pos1[3], // pos+dir 1
			pos2[0], pos2[1], pos2[2], pos2[3], // pos+dir 2 
			pos3[0], pos3[1], pos3[2], pos3[3], // pos+dir 3
			pos1[4],pos2[4],pos3[4], time] // curvature 1 2 3 + time
		);
		/*@WEBGL*/.drawArrays(gl.TRIANGLES, 0, 3);

		// Send results to post processing
		/*@WEBGL*/.bindTexture(gl.TEXTURE_2D, texture);
		/*@WEBGL*/.bindFramebuffer(gl.FRAMEBUFFER, null);

		// Apply post processing
		/*@WEBGL*/.useProgram(postProgram);
		/*@WEBGL*/.bindBuffer(gl.ARRAY_BUFFER, finalBuffer);
		/*@WEBGL*/.uniform1i(/*@WEBGL*/.getUniformLocation(postProgram, `S`), 0);

		//gl.activeTexture(gl.TEXTURE0);
		/*@WEBGL*/.bindTexture(gl.TEXTURE_2D, texture);
		/*@WEBGL*/.drawArrays(gl.TRIANGLES, 0, 3);
	}, 16);
}