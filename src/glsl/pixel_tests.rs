//! Shaders drawn in a real browser: the source as it is, minified, and as the search's moves leave it
//! give the same picture. Without Chrome or Edge this passes without checking anything, and says so.

use crate::export::Tab;
use crate::glsl::minify::minify_tree;
use crate::glsl::program::{PrintMode, split_program};
use crate::page::rename_uniforms;
use crate::rng::Rng;
use crate::search::state::SearchState;
use serde_json::json;

/// draw(api, common, programs, setup): the pixels of every program, or the first error. The setup is a
/// script with g and p, and fill(block, {member: values}) for a uniform block's buffer.
const DRAW: &str = "
var glOf = {};
var draw = (api, common, programs, setup) => {
    const g = glOf[api] ??= Object.assign(document.createElement('canvas'), {width: 8, height: 8}).getContext(api);
    const es3 = api == 'webgl2', all = [];
    g.bindBuffer(g.ARRAY_BUFFER, g.createBuffer());
    g.bufferData(g.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), g.STATIC_DRAW);
    let bound = 0;
    for (const source of programs) {
        const p = g.createProgram();
        for (const [type, text] of [
            [g.VERTEX_SHADER, (es3 ? 'in' : 'attribute') + ' vec2 zz;void main(){gl_Position=vec4(zz,0,1);}'],
            [g.FRAGMENT_SHADER, common + '\\n' + source]
        ]) {
            const s = g.createShader(type);
            g.shaderSource(s, (es3 ? '#version 300 es\\n' : '') + text);
            g.compileShader(s);
            if (!g.getShaderParameter(s, g.COMPILE_STATUS)) return 'compile: ' + g.getShaderInfoLog(s) + text;
            g.attachShader(p, s);
        }
        g.linkProgram(p);
        if (!g.getProgramParameter(p, g.LINK_STATUS)) return 'link: ' + g.getProgramInfoLog(p) + source;
        g.useProgram(p);
        const at = g.getAttribLocation(p, 'zz');
        g.enableVertexAttribArray(at);
        g.vertexAttribPointer(at, 2, g.FLOAT, false, 0, 0);
        const fill = (block, members) => {
            const k = g.getUniformBlockIndex(p, block);
            if (k == g.INVALID_INDEX) throw 'no block ' + block;
            const data = new Float32Array(g.getActiveUniformBlockParameter(p, k, g.UNIFORM_BLOCK_DATA_SIZE) / 4);
            for (const name in members) {
                const i = g.getUniformIndices(p, [name]);
                if (i[0] == g.INVALID_INDEX) throw 'no member ' + name;
                data.set(members[name], g.getActiveUniforms(p, i, g.UNIFORM_OFFSET)[0] / 4);
            }
            g.bindBufferBase(g.UNIFORM_BUFFER, bound, g.createBuffer());
            g.bufferData(g.UNIFORM_BUFFER, data, g.STATIC_DRAW);
            g.uniformBlockBinding(p, k, bound++);
        };
        try { new Function('g', 'p', 'fill', setup)(g, p, fill) } catch (e) { return 'setup: ' + e }
        g.clearColor(0, 0, 0, 0);
        g.clear(g.COLOR_BUFFER_BIT);
        g.drawArrays(g.TRIANGLES, 0, 3);
        const px = new Uint8Array(256);
        g.readPixels(0, 0, 8, 8, g.RGBA, g.UNSIGNED_BYTE, px);
        if (g.getError()) return 'an error of the context';
        all.push(...px);
    }
    return all;
}
0";

struct Case {
    api: &'static str,
    /// common, then the programs
    parts: &'static [&'static str],
    setup: &'static str,
}

const CASES: &[Case] = &[
    // array sizes
    Case {
        api: "webgl",
        parts: &[
            "precision highp float;const int N=3;uniform vec4 X[N+1];",
            "const int M=N*2-1;float f(float a[M]){float s=0.;for(int i=0;i<M;i++)s+=a[i];return s;}void main(){const int N=2;float a[M],b[N];for(int i=0;i<M;i++)a[i]=float(i)*gl_FragCoord.x;b[0]=X[3].x;b[1]=gl_FragCoord.y/9.;gl_FragColor=vec4(f(a)/90.,b[0],b[1],1);}",
        ],
        setup: "g.uniform4fv(g.getUniformLocation(p,`X`),[0,0,0,0,0,0,0,0,0,0,0,0,.4,0,0,0])",
    },
    Case {
        api: "webgl2",
        parts: &[
            "precision highp float;const uint N=4u;",
            "out vec4 O;void main(){const uint K=N>>1;vec2 a[(K|1u)*N/2u];for(int i=0;i<a.length();i++)a[i]=gl_FragCoord.xy*float(i);float c[]=float[K](.2,.6);O=vec4(a[5]/50.,c[1],float(a.length())/7.);}",
        ],
        setup: "",
    },
    // arrays of structs
    Case {
        api: "webgl",
        parts: &[
            "precision highp float;struct Light{vec3 colour;float power;};uniform Light lights[2];",
            "Light own[3];vec3 sum(Light a[2]){vec3 c=vec3(0);for(int i=0;i<2;i++)c+=a[i].colour*a[i].power;return c;}void main(){for(int i=0;i<3;i++){own[i].power=float(i)*gl_FragCoord.x/20.;own[i].colour=vec3(.1,.2,.3)*float(i+1);}Light b[2];b[0]=own[1];b[1]=own[2];b[1].colour.x+=.1;gl_FragColor=vec4(sum(b)/2.+sum(lights),1);}",
        ],
        setup: "g.uniform3f(g.getUniformLocation(p,`lights[1].colour`),.1,.2,.4);g.uniform1f(g.getUniformLocation(p,`lights[1].power`),.7);g.uniform3f(g.getUniformLocation(p,`lights[0].colour`),.3,.1,0);g.uniform1f(g.getUniformLocation(p,`lights[0].power`),.5)",
    },
    Case {
        api: "webgl2",
        parts: &[
            "precision highp float;struct Shape{vec2 at;float size;};struct Pair{Shape s[2];float k;};",
            "out vec4 O;Shape[2] both(float t){return Shape[2](Shape(vec2(t,2),1.),Shape(vec2(5,t),2.));}void main(){Shape a[]=Shape[](Shape(vec2(1),.5),Shape(vec2(3),.7)),b[2]=both(gl_FragCoord.x);Pair p=Pair(a,.5);p.s[1]=b[0];Shape c[2]=p.s;float d=length(gl_FragCoord.xy-c[1].at)/c[1].size;O=vec4(d/9.,c==p.s?p.k:0.,b[1].at.y/9.,1);}",
        ],
        setup: "",
    },
    // structs in functions
    Case {
        api: "webgl",
        parts: &[
            "precision highp float;struct S{float x;};",
            "float f(float t){struct S{vec2 a;float b;};S s=S(vec2(t,.2),.3);return s.a.x*s.b+s.a.y;}void main(){S s=S(gl_FragCoord.y/20.);{struct S{vec3 q;}r[2],e;r[0]=S(vec3(.1,.2,s.x));e=r[0];gl_FragColor=vec4(e.q,1);}S t=S(f(gl_FragCoord.x/9.));gl_FragColor.xy+=vec2(s.x,t.x);}",
        ],
        setup: "",
    },
    Case {
        api: "webgl2",
        parts: &[
            "precision highp float;",
            "out vec4 A;void main(){A=vec4(0,0,0,1);for(int i=0;i<3;i++){const int N=2;struct Hit{float d[N];int id;};Hit h=Hit(float[](gl_FragCoord.x,float(i)),i);if(h.id>0){struct Hit{vec2 u;};Hit k=Hit(vec2(h.d[0]));A.xy+=k.u/99.;}}}",
            "out vec4 B;void main(){struct Hit{float z;};Hit h=Hit(gl_FragCoord.y/9.);B=vec4(h.z,1,0,1);}",
        ],
        setup: "",
    },
    // uniform blocks
    Case {
        api: "webgl2",
        parts: &[
            "precision highp float;layout(std140)uniform Scene{vec4 tint;mat2 turn;float unused,level[3];};layout(std140)uniform Idle{vec4 rest;};uniform float T;",
            "out vec4 A;void main(){vec2 u=turn*gl_FragCoord.xy/9.;A=vec4(u,level[1]*T,1)+tint;}",
            "out vec4 B;void main(){B=tint*gl_FragCoord.x/8.+vec4(rest.xy,0,level[2]);}",
        ],
        setup: "fill(`Scene`,{[`tint`]:[.1,.2,.3,0],[`turn`]:[.5,.2,0,0,.1,.6],[`level`]:[0,0,0,0,.5,0,0,0,.8]});const l=g.getUniformLocation(p,`T`);if(l)g.uniform1f(l,.9);if(g.getUniformBlockIndex(p,`Idle`)!=1)throw'index';fill(`Idle`,{[`rest`]:[.2,.3,0,0]})",
    },
    Case {
        api: "webgl2",
        parts: &[
            "precision highp float;struct Ball{vec3 pos;float size;};const int N=2;",
            "layout(std140,row_major)uniform World{mat3 m;layout(column_major)mat3 n;Ball balls[N];mediump int count;}world;uniform Layer{vec4 colour;}layers[2];out vec4 A;void main(){vec3 q=vec3(gl_FragCoord.xy/8.,1)*world.m*world.n;for(int i=0;i<world.count;i++)q+=world.balls[i].pos*world.balls[i].size;float World=.5;A=vec4(q,1)*layers[1].colour+layers[0].colour*World;}",
        ],
        setup: "const i=`World.count`;fill(`World`,{[`World.m`]:[.5,.1,0,0,0,.4,.1,0,0,0,.3],[`World.n`]:[.9,.1,0,0,0,.7,.1,0,.2,0,.8],[`World.balls[0].pos`]:[.1,0,.1],[`World.balls[0].size`]:[.9],[`World.balls[1].pos`]:[0,.2,.1],[`World.balls[1].size`]:[.5],[i]:new Float32Array(new Int32Array([2]).buffer)});fill(`Layer[0]`,{});fill(`Layer[1]`,{[`Layer.colour`]:[.9,.8,.7,1]})",
    },
];

#[test]
fn the_same_picture() {
    let Some(mut tab) = Tab::open("<html><body></body></html>") else { return };
    tab.eval(DRAW);
    let mut draw = |c: &Case, code: &[String], setup: &str| -> Vec<i64> {
        let v = tab.eval(&format!("draw({}, {}, {}, {})", json!(c.api), json!(code[0]), json!(code[1..]), json!(setup)));
        let Some(all) = v.as_array() else { panic!("{v}\nof {code:#?}") };
        all.iter().map(|x| x.as_i64().unwrap()).collect()
    };
    for c in CASES {
        let parts: Vec<String> = c.parts.iter().map(|p| p.to_string()).collect();
        let want = draw(c, &parts, c.setup);
        assert!(want.iter().any(|&x| x > 0 && x < 255), "a flat picture: {parts:?}");
        let names = ["common", "scene", "post"];
        let sources: Vec<(String, String)> = names.iter().map(|n| n.to_string()).zip(parts).collect();
        let mut check = |m: &mut crate::glsl::ast::Module, setup: &str| {
            let code = split_program(m, PrintMode::Checked, None).unwrap();
            let got = draw(c, &code, setup);
            // (a flipped sum may round the other way)
            let same = got.len() == want.len() && got.iter().zip(&want).all(|(a, b)| (a - b).abs() <= 1);
            assert!(same, "another picture:\n{code:#?}\nof\n{sources:#?}");
        };
        check(&mut minify_tree(&sources, &[], None, 1, false).unwrap(), c.setup);
        let m = minify_tree(&sources, &["dce", "inline", "simplify", "reuse"], None, 1, false).unwrap();
        check(&mut m.clone(), c.setup);
        let mut s = SearchState::new(m, true, true).unwrap();
        let mut rand = Rng::new(1);
        for round in 0..12 {
            let mut now = s.clone();
            now.apply_names();
            now.verify().unwrap();
            let uniforms = now.uniforms();
            check(&mut now.module, &rename_uniforms(c.setup, &uniforms));
            for _ in 0..round * 20 {
                s.mutate(&mut rand);
            }
        }
    }
}
