const PI: f32 = 3.14159265;
const FAR: f32 = 1e30;
const MISS: u32 = 0xffffffffu;
const SKY_CELLS: u32 = 32768u;
const CELL_PDF: f32 = f32(SKY_CELLS) / (4.0 * PI);
struct Config {
    inverse: mat4x4<f32>,
    image: vec4<u32>,
    options: vec4<u32>,
    offsets: vec4<u32>,
    sky: vec4<u32>,
    lens_eye: vec4<f32>,
    lens_right: vec4<f32>,
    lens_up: vec4<f32>,
    lens_forward: vec4<f32>,
}
struct Guide { albedo_depth: vec4<f32>, normal: vec4<f32> }
@group(0) @binding(0) var<uniform> config: Config;
@group(0) @binding(1) var<storage, read> scene: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> guides: array<Guide>;
@group(0) @binding(3) var<storage, read_write> color: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read_write> filtered: array<vec4<f32>>;
@group(0) @binding(5) var<storage, read_write> rgba: array<u32>;

fn hash(value: u32) -> u32 {
    var n = value;
    n = (n ^ (n >> 16u)) * 0x7feb352du;
    n = (n ^ (n >> 15u)) * 0x846ca68bu;
    return n ^ (n >> 16u);
}
fn random(rng: ptr<function, u32>) -> f32 {
    *rng += 0x9e3779b9u;
    return f32(hash(*rng) >> 8u) * (1.0 / 16777216.0);
}
fn luminance(v: vec3<f32>) -> f32 { return dot(v, vec3(0.2126, 0.7152, 0.0722)); }
fn epsilon(p: vec3<f32>) -> f32 { return 0.000002 * max(1.0, max(abs(p.x), max(abs(p.y), abs(p.z)))); }
fn spawn(p: vec3<f32>, n: vec3<f32>, d: vec3<f32>) -> vec3<f32> {
    return p + n * epsilon(p) * select(-1.0, 1.0, dot(n,d) >= 0.0);
}
fn hemisphere(n: vec3<f32>, z: f32, phi: f32) -> vec3<f32> {
    let axis = select(vec3(0.0,0.0,1.0),vec3(1.0,0.0,0.0),abs(n.z) > 0.99);
    let x = normalize(cross(axis,n));
    let y = cross(n,x);
    return sqrt(max(0.0,1.0-z*z))*(cos(phi)*x+sin(phi)*y) + z*n;
}
fn cosine(n: vec3<f32>, rng: ptr<function,u32>) -> vec3<f32> {
    return hemisphere(n,sqrt(random(rng)),2.0*PI*random(rng));
}
fn power(a: f32, b: f32) -> f32 {
    let scale = max(a,b);
    if scale <= 0.0 { return 0.0; }
    let x = a/scale;
    let y = b/scale;
    return x*x/(x*x+y*y);
}
struct Hit { index: u32, t: f32, uv: vec2<f32> }
fn uv_at(t: u32, bary: vec2<f32>) -> vec2<f32> {
    let uv = scene[t+14u];
    return uv.xy*(1.0-bary.x-bary.y)+uv.zw*bary.x+scene[t+15u].xy*bary.y;
}
fn material_map(t: u32, bary: vec2<f32>, channel: u32) -> vec4<f32> {
    let offset = bitcast<u32>(scene[t+15u].z);
    if offset==0u {
        if channel==1u { return vec4(0.0,0.0,1.0,scene[t+9u].x); }
        if channel==2u { return vec4(scene[t+8u].xyz,scene[t+9u].y); }
        return scene[t+7u];
    }
    let bounds = scene[offset];
    let mode_size = scene[t + 15u].w;
    let size_f = max(abs(mode_size), 1.0);
    let size = u32(size_f);
    let p = offset + 1u + channel;
    if mode_size > 0.0 {
        let size_i = i32(size);
        let uv = fract(uv_at(t, bary));
        let pos = uv * size_f - vec2(0.5);
        let ix = i32(floor(pos.x));
        let iy = i32(floor(pos.y));
        let ax = u32(((ix % size_i) + size_i) % size_i);
        let ay = u32(((iy % size_i) + size_i) % size_i);
        let bx = (ax + 1u) % size;
        let by = (ay + 1u) % size;
        let fx = pos.x - floor(pos.x);
        let fy = pos.y - floor(pos.y);
        return mix(
            mix(scene[p + 3u * (ay * size + ax)], scene[p + 3u * (ay * size + bx)], fx),
            mix(scene[p + 3u * (by * size + ax)], scene[p + 3u * (by * size + bx)], fx),
            fy,
        );
    }
    let pos = clamp((uv_at(t, bary) - bounds.xy) / bounds.zw, vec2(0.0), vec2(1.0)) * (size_f - 1.0);
    let a = vec2<u32>(pos);
    let b = min(a + vec2(1u), vec2(size - 1u));
    return mix(
        mix(scene[p + 3u * (a.y * size + a.x)], scene[p + 3u * (a.y * size + b.x)], fract(pos.x)),
        mix(scene[p + 3u * (b.y * size + a.x)], scene[p + 3u * (b.y * size + b.x)], fract(pos.x)),
        fract(pos.y),
    );
}
fn mapped_normal(t: u32, bary: vec2<f32>, normal: vec3<f32>, geom: vec3<f32>) -> vec3<f32> {
    if bitcast<u32>(scene[t+15u].z)==0u { return normal; }
    let uv = scene[t+14u];
    let a = uv.zw-uv.xy;
    let b = scene[t+15u].xy-uv.xy;
    let det = a.x*b.y-a.y*b.x;
    let p = scene[t].xyz;
    var tangent = normalize(cross(select(vec3(0.0,0.0,1.0),vec3(1.0,0.0,0.0),abs(normal.z)>0.99),normal));
    var bitangent = cross(normal,tangent);
    if abs(det)>1e-8 {
        let e1 = scene[t+1u].xyz-p;
        let e2 = scene[t+2u].xyz-p;
        let raw = (e1*b.y-e2*a.y)/det;
        let flat = raw-normal*dot(normal,raw);
        if dot(flat,flat)>1e-10 { tangent = normalize(flat); }
        bitangent = cross(normal,tangent);
        let raw_b = (e2*a.x-e1*b.x)/det;
        bitangent *= sign(dot(bitangent,raw_b));
    }
    let map = material_map(t,bary,1u).xyz;
    let mapped = normalize(tangent*map.x+bitangent*map.y+normal*map.z);
    return select(normal,mapped,dot(mapped,geom)>0.0);
}
fn covered(t: u32, bary: vec2<f32>, rng: ptr<function,u32>) -> bool {
    let cutoff = scene[t+12u].w;
    if cutoff >= 0.0 { return material_map(t,bary,0u).w >= cutoff; }
    if cutoff < -1.5 || scene[t+7u].w < 0.999 {
        return random(rng) < clamp(material_map(t,bary,0u).w,0.0,1.0);
    }
    return true;
}
fn intersect(o: vec3<f32>, d: vec3<f32>, limit: f32, object: u32, any_hit: bool, rng: ptr<function,u32>) -> Hit {
    var hit = Hit(MISS, limit, vec2(0.0));
    let inv = 1.0 / select(d, vec3(1e-20), abs(d)<vec3(1e-20));
    var node = 0u;
    while node < config.offsets.y {
        let address = config.offsets.x + node * 3u;
        let lo = scene[address];
        let hi = scene[address+1u];
        let a = (lo.xyz-o)*inv;
        let b = (hi.xyz-o)*inv;
        let near = max(min(a,b),vec3(0.0));
        let far = min(max(a,b),vec3(hit.t));
        if max(near.x,max(near.y,near.z)) > min(far.x,min(far.y,far.z)) {
            node = bitcast<u32>(lo.w);
            continue;
        }
        let count = bitcast<u32>(scene[address+2u].x);
        let first = bitcast<u32>(hi.w);
        for (var i = first; i < first+count; i++) {
            let t = i*16u;
            if object != MISS && bitcast<u32>(scene[t+6u].w) != object { continue; }
            let p = scene[t].xyz;
            let e1 = scene[t+1u].xyz - p;
            let e2 = scene[t+2u].xyz - p;
            let h = cross(d,e2);
            let determinant = dot(e1,h);
            if abs(determinant) < 1e-8 { continue; }
            let s = o-p;
            let u = dot(s,h)/determinant;
            if u<0.0 || u>1.0 { continue; }
            let q = cross(s,e1);
            let v = dot(d,q)/determinant;
            if v<0.0 || u+v>1.0 { continue; }
            let distance = dot(e2,q)/determinant;
            if distance <= 1e-6 || distance >= hit.t { continue; }
            if object == MISS && !covered(t,vec2(u,v),rng) { continue; }
            hit = Hit(i,distance,vec2(u,v));
            if any_hit { return hit; }
        }
        node++;
    }
    return hit;
}
fn sky_index(d: vec3<f32>) -> u32 {
    var phi = atan2(d.y,d.x);
    if phi < 0.0 { phi += 2.0 * PI; }
    return min(255u,u32(phi * (256.0/(2.0*PI)))) + 256u * min(127u,u32((d.z+1.0)*64.0));
}
fn sky_color(d: vec3<f32>) -> vec3<f32> {
    if config.sky.y == 0u { return vec3(0.0); }
    var phi = atan2(d.y, d.x);
    if phi < 0.0 { phi += 2.0 * PI; }
    let fx = phi * (256.0 / (2.0 * PI)) - 0.5;
    let fy = clamp((d.z + 1.0) * 64.0 - 0.5, 0.0, 127.0);
    let ix = i32(floor(fx));
    let x0 = u32(((ix % 256) + 256) % 256);
    let x1 = (x0 + 1u) % 256u;
    let y0 = u32(floor(fy));
    let y1 = min(y0 + 1u, 127u);
    let tx = fx - floor(fx);
    let ty = fy - f32(y0);
    let c00 = scene[config.sky.x + x0 + 256u * y0].xyz;
    let c10 = scene[config.sky.x + x1 + 256u * y0].xyz;
    let c01 = scene[config.sky.x + x0 + 256u * y1].xyz;
    let c11 = scene[config.sky.x + x1 + 256u * y1].xyz;
    return mix(mix(c00, c10, tx), mix(c01, c11, tx), ty);
}
fn cell_probability(index: u32) -> f32 {
    var before = 0.0;
    if index > 0u { before = scene[config.sky.x+index-1u].w; }
    return scene[config.sky.x+index].w - before;
}
fn sky_pdf(d: vec3<f32>) -> f32 {
    if config.sky.y == 0u { return 0.0; }
    return scene[config.offsets.z].y * cell_probability(sky_index(d)) * CELL_PDF;
}
fn area_pdf(t: u32, delta: vec3<f32>) -> f32 {
    let cosine = dot(scene[t+6u].xyz, -normalize(delta));
    let facing = select(abs(cosine),max(0.0,cosine),scene[t+13u].z > 0.5);
    if facing <= 0.0 { return 0.0; }
    return scene[t+13u].x*dot(delta,delta)/(facing*scene[t+8u].w);
}
struct LightSample { d: vec3<f32>, distance: f32, energy: vec3<f32>, pdf: f32, delta: bool }
fn sample_light(p: vec3<f32>, rng: ptr<function,u32>) -> LightSample {
    let none = LightSample(vec3(0.0),0.0,vec3(0.0),0.0,false);
    let choice = random(rng);
    for (var i=0u; i<config.offsets.w; i++) {
        let at = config.offsets.z+3u*i;
        let header = scene[at];
        if choice >= header.x { continue; }
        if header.z == 0.0 {
            let r = random(rng);
            var lo = 0u;
            var hi = SKY_CELLS-1u;
            while lo < hi {
                let mid = (lo+hi)/2u;
                if r < scene[config.sky.x+mid].w { hi = mid; } else { lo = mid+1u; }
            }
            let phi = (f32(lo%256u)+random(rng))* (2.0*PI/256.0);
            let z = (f32(lo/256u)+random(rng))*(2.0/128.0)-1.0;
            let radius = sqrt(max(0.0,1.0-z*z));
            let d = vec3(radius*cos(phi),radius*sin(phi),z);
            return LightSample(d,FAR,scene[config.sky.x+lo].xyz,header.y*cell_probability(lo)*CELL_PDF,false);
        }
        if header.z == 1.0 {
            let t = bitcast<u32>(header.w)*16u;
            let u = sqrt(random(rng));
            let v = random(rng);
            let tri_bary = vec2(u*(1.0-v),u*v);
            if !covered(t,tri_bary,rng) { return none; }
            let q = scene[t].xyz*(1.0-u) + scene[t+1u].xyz*u*(1.0-v) + scene[t+2u].xyz*u*v;
            let delta = q-p;
            let len = length(delta);
            if len < 1e-6 { return none; }
            let em = max(material_map(t,tri_bary,2u).xyz,vec3(0.0));
            return LightSample(delta/len,len,em,area_pdf(t,delta),false);
        }
        if header.z == 2.0 {
            return LightSample(scene[at+1u].xyz,FAR,scene[at+2u].xyz,header.y,true);
        }
        let delta = scene[at+1u].xyz-p;
        let len = length(delta);
        if len < 1e-6 { return none; }
        return LightSample(delta/len,len,scene[at+2u].xyz/(len*len),header.y,true);
    }
    return none;
}
struct Surface {
    n: vec3<f32>, geom: vec3<f32>, wo: vec3<f32>, base: vec3<f32>,
    rough: f32, metal: f32, glass: f32, sss: f32, eta: f32, thin: bool,
}
fn fresnel(oh: f32, eta: f32) -> vec2<f32> {
    let sin2 = eta*eta*max(0.0,1.0-oh*oh);
    if sin2 >= 1.0 { return vec2(1.0,0.0); }
    let ct = sqrt(1.0-sin2);
    let rs = (eta*oh-ct)/(eta*oh+ct);
    let rp = (oh-eta*ct)/(oh+eta*ct);
    return vec2(0.5*(rs*rs+rp*rp),ct);
}
fn weights(s: Surface) -> vec4<f32> {
    let dielectric = 1.0-s.metal;
    let remaining = dielectric*(1.0-s.glass);
    let f = (1.0-s.eta)/(1.0+s.eta);
    let diffuse = remaining*(1.0-f*f);
    return vec4(diffuse*(1.0-s.sss),s.metal+remaining*f*f,dielectric*s.glass,diffuse*s.sss);
}
fn mask(c: f32, a2: f32) -> f32 {
    return 2.0*c/(c+sqrt(a2+(1.0-a2)*c*c));
}
fn bsdf(s: Surface, w: vec4<f32>, wi: vec3<f32>) -> vec4<f32> {
    let ni = dot(s.n,wi);
    let no = dot(s.n,s.wo);
    if ni<=0.0 || no<=0.0 || dot(wi,s.geom)<=0.0 { return vec4(0.0); }
    var pdf = w.x*ni/PI;
    var value = s.base*pdf;
    if s.rough > 0.0 {
        let micro_normal = normalize(wi+s.wo);
        let oh = dot(s.wo,micro_normal);
        let nh = dot(s.n,micro_normal);
        if oh>0.0 && nh>0.0 {
            let a = max(0.001,s.rough*s.rough);
            let a2 = a*a;
            let d = max(0.0,1.0-nh*nh)+nh*nh*a2;
            let distribution = a2/(PI*d*d);
            let f = fresnel(oh,s.eta).x;
            let glass = select(w.z*f,0.0,s.thin);
            let spec = s.metal*mix(s.base,vec3(1.0),pow(1.0-oh,5.0)) + vec3((1.0-s.metal)*(1.0-s.glass)*f+glass);
            value += spec*distribution*mask(ni,a2)*mask(no,a2)/(4.0*no);
            pdf += (w.y+glass)*distribution*nh/(4.0*oh);
        }
    }
    return vec4(value,pdf);
}
fn direct(light: LightSample, value: vec4<f32>, p: vec3<f32>, geom: vec3<f32>, rng: ptr<function,u32>) -> vec3<f32> {
    if light.pdf <= 0.0 || all(value.xyz <= vec3(0.0)) { return vec3(0.0); }
    if intersect(spawn(p,geom,light.d),light.d,light.distance-4.0*epsilon(p),MISS,true,rng).index != MISS {
        return vec3(0.0);
    }
    return light.energy*value.xyz*select(power(light.pdf,value.w),1.0,light.delta)/light.pdf;
}
struct Walk { point: vec3<f32>, normal: vec3<f32>, weight: vec3<f32> }
fn scatter(t: u32, object: u32, point: vec3<f32>, n: vec3<f32>, rng: ptr<function,u32>) -> Walk {
    let ch = min(2u,u32(3.0*random(rng)));
    let radius = max(1e-6,scene[t+12u][ch]);
    let albedo = clamp(scene[t+11u][ch],0.0,1.0);
    var o = point-n*epsilon(point);
    var d = cosine(-n,rng);
    for (var i=0u; i<64u; i++) {
        let distance = -log(1.0-random(rng))*radius;
        let exit = intersect(o,d,distance,object,false,rng);
        if exit.index != MISS {
            var w = vec3(0.0);
            w[ch] = 3.0;
            return Walk(o+d*exit.t,scene[exit.index*16u+6u].xyz,w);
        }
        if random(rng)>=albedo { break; }
        o += d*distance;
        d = hemisphere(vec3(0.0,0.0,1.0),2.0*random(rng)-1.0,2.0*PI*random(rng));
    }
    return Walk(point,n,vec3(0.0));
}
fn integrate(origin: vec3<f32>, direction: vec3<f32>, limit: f32, rng: ptr<function,u32>, guide: ptr<function,Guide>) -> vec3<f32> {
    var o = origin;
    var d = direction;
    var far = limit;
    var result = vec3(0.0);
    var weight = vec3(1.0);
    var media: array<u32, 64>;
    var depth = 0u;
    var pdf = 0.0;
    var previous = origin;
    for (var bounce=0u; bounce<=config.image.w; bounce++) {
        let hit = intersect(o,d,far,MISS,false,rng);
        if hit.index == MISS {
            if depth == 0u { result += weight*sky_color(d)*select(power(pdf,sky_pdf(d)),1.0,pdf<=0.0); }
            break;
        }
        if depth > 0u {
            let medium = scene[media[depth-1u]+10u];
            weight *= pow(clamp(medium.xyz,vec3(0.0),vec3(1.0)),vec3(hit.t/max(medium.w,1e-20)));
        }
        let t = hit.index*16u;
        let p = o+d*hit.t;
        let normal = scene[t+6u].xyz;
        let front = dot(d,normal)<0.0;
        let gn = select(-normal,normal,front);
        let properties = scene[t+13u];
        let base = clamp(material_map(t,hit.uv,0u).xyz,vec3(0.0),vec3(1.0));
        let m1 = material_map(t,hit.uv,1u);
        let m2 = material_map(t,hit.uv,2u);
        var n = normalize(scene[t+3u].xyz*(1.0-hit.uv.x-hit.uv.y)+scene[t+4u].xyz*hit.uv.x+scene[t+5u].xyz*hit.uv.y);
        if dot(n,gn)<0.0 { n = -n; }
        n = mapped_normal(t,hit.uv,n,gn);
        if dot(n,-d)<=0.0 { n = gn; }
        if bounce == 0u { *guide = Guide(vec4(base,hit.t),vec4(n,0.0)); }
        if front || properties.z == 0.0 {
            let em = select(max(m2.xyz,vec3(0.0)),scene[t+8u].xyz,properties.z > 0.5);
            result += weight*em*select(power(pdf,area_pdf(t,p-previous)),1.0,pdf<=0.0);
        }
        if properties.z > 0.5 || bounce == config.image.w { break; }
        let mat = scene[t+9u];
        let object = bitcast<u32>(scene[t+6u].w);
        let closed = properties.y > 0.5;
        let ior = clamp(mat.w,1.0,3.0);
        var current = 1.0;
        if depth > 0u { current = clamp(scene[media[depth-1u]+9u].w,1.0,3.0); }
        var exiting = MISS;
        if !front && closed {
            for (var j=depth; j>0u; j--) {
                if bitcast<u32>(scene[media[j-1u]+6u].w)==object { exiting = j-1u; break; }
            }
        }
        var eta = current/ior;
        if !front && closed {
            eta = ior;
            if exiting != MISS {
                eta = current;
                if exiting > 0u { eta /= clamp(scene[media[exiting-1u]+9u].w,1.0,3.0); }
                if exiting + 1u < depth { eta = 1.0; }
            }
        }
        let surface = Surface(n,gn,-d,base,clamp(m1.w,0.0,1.0),clamp(m2.w,0.0,1.0),
            clamp(mat.z,0.0,1.0),select(0.0,clamp(scene[t+11u].w,0.0,1.0),front&&closed),eta,!closed);
        let w = weights(surface);
        let light = sample_light(p,rng);
        result += weight*direct(light,bsdf(surface,w,light.d),p,gn,rng);
        let choice = random(rng);
        var wi = vec3(0.0);
        var factor = vec3(1.0);
        var delta = false;
        var refracted = false;
        var origin_next = p;
        var normal_next = gn;
        if choice < w.x {
            wi = cosine(n,rng);
        } else if choice < w.x+w.y+w.z {
            let dielectric = choice >= w.x+w.y;
            let mirror = surface.rough == 0.0;
            var micro_normal = n;
            if dielectric && (mirror || !closed) { micro_normal = gn; }
            else if !mirror {
                let a = max(0.001,surface.rough*surface.rough);
                let u = random(rng);
                micro_normal = hemisphere(n,sqrt((1.0-u)/(1.0+(a*a-1.0)*u)),2.0*PI*random(rng));
            }
            let oh = dot(-d,micro_normal);
            if oh <= 0.0 { break; }
            let f = fresnel(oh,eta);
            wi = reflect(d,micro_normal);
            if dielectric {
                if random(rng) >= select(2.0*f.x/(1.0+f.x),f.x,closed) {
                    wi = select(d,refract(d,micro_normal,eta),closed);
                    if dot(wi,gn)>=0.0 || dot(wi,n)>=0.0 { break; }
                    delta = true;
                    refracted = true;
                    if closed {
                        factor = vec3(eta*eta);
                        if !mirror {
                            let a = max(0.001,surface.rough*surface.rough);
                            let no = dot(-d,n);
                            factor *= mask(-dot(n,wi),a*a)*mask(no,a*a)*oh/max(1e-6,no*dot(n,micro_normal));
                        }
                    }
                } else { delta = mirror || !closed; }
            } else if mirror {
                let spec = surface.metal*mix(base,vec3(1.0),pow(1.0-oh,5.0))
                    + vec3((1.0-surface.metal)*(1.0-surface.glass)*f.x);
                factor = spec/w.y;
                delta = true;
            }
            if !refracted && dot(wi,gn)<=0.0 { break; }
        } else if w.w>0.0 {
            let walk = scatter(t,object,p,gn,rng);
            if all(walk.weight == vec3(0.0)) { break; }
            weight *= base*walk.weight;
            let sample = sample_light(walk.point,rng);
            let p_light = max(0.0,dot(walk.normal,sample.d))/PI;
            result += weight*direct(sample,vec4(p_light),walk.point,walk.normal,rng);
            wi = cosine(walk.normal,rng);
            origin_next = walk.point;
            normal_next = walk.normal;
            pdf = max(0.0,dot(wi,walk.normal))/PI;
            delta = true;
        } else { break; }
        if !delta {
            let value = bsdf(surface,w,wi);
            if value.w<=0.0 { break; }
            factor = value.xyz/value.w;
            pdf = value.w;
        } else if choice < w.x+w.y+w.z { pdf = 0.0; }
        if refracted && closed {
            if front && depth < 64u {
                media[depth] = t;
                depth++;
            } else if exiting != MISS {
                for (var j=exiting; j+1u<depth; j++) { media[j]=media[j+1u]; }
                depth--;
            }
        }
        weight *= factor;
        previous = origin_next;
        o = spawn(origin_next,normal_next,wi);
        d = wi;
        far = FAR;
        let strength = max(weight.x,max(weight.y,weight.z));
        if !(strength > 0.0 && strength < FAR) { break; }
        if bounce >= 3u {
            let probability = clamp(strength,0.05,0.95);
            if random(rng)>=probability { break; }
            weight /= probability;
        }
    }
    return result;
}

@compute @workgroup_size(8,8)
fn trace_image(@builtin(global_invocation_id) invocation: vec3<u32>) {
    let id = invocation + vec3(0u,config.sky.z,0u);
    if any(id.xy >= config.image.xy) { return; }
    let index = id.y*config.image.x+id.x;
    var rng = hash(index ^ hash(config.options.x));
    var sum = vec3(0.0);
    var squared = 0.0;
    for (var s=0u; s<config.image.z; s++) {
        let xy = (vec2<f32>(id.xy)+vec2(random(&rng),random(&rng)))/vec2<f32>(config.image.xy)*vec2(2.0,-2.0)+vec2(-1.0,1.0);
        let near4 = config.inverse*vec4(xy,-1.0,1.0);
        let far4 = config.inverse*vec4(xy,1.0,1.0);
        var o = near4.xyz/near4.w;
        var d = far4.xyz/far4.w-o;
        var max_dist = length(d);
        var dir = normalize(d);
        if config.lens_eye.w > 0.0 && config.lens_right.w > 0.0 {
            let cos_theta = max(dot(dir, config.lens_forward.xyz), 1e-6);
            let focus_point = config.lens_eye.xyz + dir * (config.lens_right.w / cos_theta);
            let r = config.lens_eye.w * sqrt(random(&rng));
            let theta = 2.0 * PI * random(&rng);
            let lens_o = config.lens_eye.xyz + config.lens_right.xyz * (r * cos(theta)) + config.lens_up.xyz * (r * sin(theta));
            dir = normalize(focus_point - lens_o);
            let cos_dir = max(dot(dir, config.lens_forward.xyz), 1e-6);
            let t_near = max(config.lens_up.w / cos_dir, 0.0);
            let t_far = max(config.lens_forward.w / cos_dir, t_near + 1e-4);
            o = lens_o + dir * t_near;
            max_dist = t_far - t_near;
        }
        var guide = Guide(vec4(0.0),vec4(0.0));
        let value = integrate(o,dir,max_dist,&rng,&guide);
        if all(abs(value)<vec3(FAR)) {
            sum += value;
            let lum = luminance(value);
            squared += lum*lum;
        }
        if s==0u && config.options.w != 0u { guides[index] = guide; }
    }
    let n = f32(config.image.z);
    let average = sum/n;
    let lum = luminance(average);
    color[index] = vec4(average,max(0.0,(squared/n-lum*lum)/max(1.0,n-1.0)));
}
@compute @workgroup_size(8,8)
fn filter_image(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= config.image.xy) { return; }
    let index = id.y*config.image.x+id.x;
    let a = guides[index];
    let c = color[index];
    let step = i32(config.options.z);
    var sum = c.xyz*4.0;
    var total = 4.0;
    for (var y=-1; y<=1; y++) {
        for (var x=-1; x<=1; x++) {
            if x==0 && y==0 { continue; }
            let q = vec2<i32>(id.xy)+vec2(x,y)*step;
            if any(q<vec2(0)) || any(q>=vec2<i32>(config.image.xy)) { continue; }
            let j = u32(q.y)*config.image.x+u32(q.x);
            let b = guides[j];
            if (a.albedo_depth.w==0.0)!=(b.albedo_depth.w==0.0) { continue; }
            let v = color[j];
            let normal = select(pow(clamp(dot(a.normal.xyz,b.normal.xyz),0.0,1.0),24.0),1.0,a.albedo_depth.w==0.0);
            let depth = abs(a.albedo_depth.w-b.albedo_depth.w)/(0.001+0.025*a.albedo_depth.w*f32(step));
            let albedo = length(a.albedo_depth.xyz-b.albedo_depth.xyz)*12.0;
            let lc = luminance(c.xyz);
            let ln = luminance(v.xyz);
            let variance = max(0.0,c.w+v.w);
            let difference = abs(lc-ln)/(0.02+0.12*max(lc,ln)+3.0*sqrt(variance));
            let w = select(1.0,2.0,x==0||y==0)*normal*exp(-(depth+albedo+difference));
            sum += w*v.xyz;
            total += w;
        }
    }
    filtered[index] = vec4(sum/total,c.w);
}
@compute @workgroup_size(8,8)
fn finish_image(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= config.image.xy) { return; }
    let index = id.y*config.image.x+id.x;
    let x = max(vec3(0.0),color[index].xyz*bitcast<f32>(config.options.y));
    let mapped = clamp(x*(2.51*x+vec3(0.03))/(x*(2.43*x+vec3(0.59))+vec3(0.14)),vec3(0.0),vec3(1.0));
    let rgb = pow(mapped,vec3(1.0/2.2));
    rgba[index] = pack4x8unorm(vec4(rgb,1.0));
}
