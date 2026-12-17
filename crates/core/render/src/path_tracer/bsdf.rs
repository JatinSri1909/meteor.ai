use super::{max_channel, Rng, WHITE};
use math::{orthonormal_basis, Vec3};
use std::f32::consts::{PI, TAU};

pub(super) fn hemisphere(n: Vec3, z: f32, phi: f32) -> Vec3 {
    let (x, y) = orthonormal_basis(n);
    let r = (1.0 - z * z).max(0.0).sqrt();
    x * (r * phi.cos()) + y * (r * phi.sin()) + n * z
}

pub(super) fn cosine(n: Vec3, rng: &mut Rng) -> Vec3 {
    hemisphere(n, rng.next().sqrt(), TAU * rng.next())
}

fn reflect(wo: Vec3, n: Vec3) -> Vec3 {
    n * (2.0 * wo.dot(n)) - wo
}

pub(super) fn fresnel(cosine: f32, eta: f32) -> (f32, f32) {
    let sin2 = eta * eta * (1.0 - cosine * cosine).max(0.0);
    if sin2 >= 1.0 {
        return (1.0, 0.0);
    }
    let ct = (1.0 - sin2).sqrt();
    let rs = (eta * cosine - ct) / (eta * cosine + ct);
    let rp = (cosine - eta * ct) / (cosine + eta * ct);
    (0.5 * (rs * rs + rp * rp), ct)
}

pub(super) struct Bsdf {
    pub n: Vec3,
    pub geom: Vec3,
    pub wo: Vec3,
    pub color: Vec3,
    pub metal: f32,
    pub roughness: f32,
    pub transmission: f32,
    pub subsurface: f32,
    pub eta: f32,
    pub thin: bool,
}

pub(super) enum Event {
    Surface {
        direction: Vec3,
        weight: Vec3,
        pdf: f32,
        refracted: bool,
    },
    Subsurface {
        weight: Vec3,
    },
}

impl Bsdf {
    fn weights(&self) -> [f32; 4] {
        let dielectric = 1.0 - self.metal;
        let remaining = dielectric * (1.0 - self.transmission);
        let f0 = ((1.0 - self.eta) / (1.0 + self.eta)).powi(2);
        let specular = self.metal + remaining * f0;
        let diffuse = remaining * (1.0 - f0);
        [
            diffuse * (1.0 - self.subsurface),
            specular,
            dielectric * self.transmission,
            diffuse * self.subsurface,
        ]
    }

    fn alpha(&self) -> f32 {
        self.roughness.powi(2).max(0.001)
    }

    fn distribution(&self, nh: f32) -> f32 {
        let a2 = self.alpha().powi(2);
        let denom = (1.0 - nh * nh).max(0.0) + nh * nh * a2;
        a2 / (PI * denom * denom)
    }

    fn masking(&self, cosine: f32) -> f32 {
        let a2 = self.alpha().powi(2);
        2.0 * cosine / (cosine + (a2 + (1.0 - a2) * cosine * cosine).sqrt())
    }

    fn half_vector(&self, rng: &mut Rng) -> Vec3 {
        let u = rng.next();
        let cos = ((1.0 - u) / (1.0 + (self.alpha().powi(2) - 1.0) * u)).sqrt();
        hemisphere(self.n, cos, TAU * rng.next())
    }

    /// Returns BSDF times the outgoing cosine and the full directional PDF.
    pub fn eval(&self, wi: Vec3) -> (Vec3, f32) {
        let ni = self.n.dot(wi);
        let no = self.n.dot(self.wo);
        if ni <= 0.0 || no <= 0.0 || wi.dot(self.geom) <= 0.0 {
            return (Vec3::ZERO, 0.0);
        }
        let [diffuse, spec, glass, _] = self.weights();
        let mut value = self.color * (diffuse * ni / PI);
        let mut pdf = diffuse * ni / PI;
        if self.roughness > 0.0 {
            let half = (wi + self.wo).normalized_or(self.n);
            let oh = self.wo.dot(half);
            let nh = self.n.dot(half);
            if oh > 0.0 && nh > 0.0 {
                let (f, _) = fresnel(oh, self.eta);
                let d = self.distribution(nh);
                let metal_f = self.color.lerp(WHITE, (1.0 - oh).powi(5));
                let opaque = self.metal * metal_f
                    + WHITE * ((1.0 - self.metal) * (1.0 - self.transmission) * f);
                let glass_f = if self.thin { 0.0 } else { glass * f };
                value += (opaque + WHITE * glass_f)
                    * (d * self.masking(ni) * self.masking(no) / (4.0 * no));
                pdf += (spec + glass_f) * d * nh / (4.0 * oh);
            }
        }
        (value, pdf)
    }

    pub fn sample(&self, rng: &mut Rng) -> Option<Event> {
        let [diffuse, spec, glass, sss] = self.weights();
        let u = rng.next();
        let mirror = self.roughness == 0.0;
        let direction = if u < diffuse {
            cosine(self.n, rng)
        } else if u < diffuse + spec {
            let h = if mirror {
                self.n
            } else {
                self.half_vector(rng)
            };
            if self.wo.dot(h) <= 0.0 {
                return None;
            }
            let direction = reflect(self.wo, h);
            if mirror {
                let cos = self.wo.dot(h);
                let (f, _) = fresnel(cos, self.eta);
                let weight = self.color.lerp(WHITE, (1.0 - cos).powi(5)) * self.metal
                    + WHITE * ((1.0 - self.metal) * (1.0 - self.transmission) * f);
                return (direction.dot(self.geom) > 0.0).then_some(Event::Surface {
                    direction,
                    weight: weight / spec,
                    pdf: 0.0,
                    refracted: false,
                });
            }
            direction
        } else if u < diffuse + spec + glass {
            let h = if mirror || self.thin {
                self.geom
            } else {
                self.half_vector(rng)
            };
            let oh = self.wo.dot(h);
            if oh <= 0.0 {
                return None;
            }
            let (f, ct) = fresnel(oh, self.eta);
            let f = if self.thin { 2.0 * f / (1.0 + f) } else { f };
            if rng.next() < f {
                let direction = reflect(self.wo, h);
                if mirror || self.thin {
                    return (direction.dot(self.geom) > 0.0).then_some(Event::Surface {
                        direction,
                        weight: WHITE,
                        pdf: 0.0,
                        refracted: false,
                    });
                }
                direction
            } else {
                let direction = if self.thin {
                    -self.wo
                } else {
                    (-self.wo * self.eta + h * (self.eta * oh - ct)).normalized_or(-self.geom)
                };
                if direction.dot(self.geom) >= 0.0 || direction.dot(self.n) >= 0.0 {
                    return None;
                }
                // The microfacet directional Jacobian cancels against the sampled PDF.
                let masking = if mirror || self.thin {
                    1.0
                } else {
                    self.masking(-self.n.dot(direction)) * self.masking(self.wo.dot(self.n)) * oh
                        / (self.wo.dot(self.n) * self.n.dot(h))
                };
                let weight = masking * if self.thin { 1.0 } else { self.eta.powi(2) };
                return Some(Event::Surface {
                    direction,
                    weight: WHITE * weight,
                    pdf: 0.0,
                    refracted: true,
                });
            }
        } else if sss > 0.0 {
            return Some(Event::Subsurface { weight: self.color });
        } else {
            return None;
        };
        let (value, pdf) = self.eval(direction);
        (pdf > 0.0 && max_channel(value) > 0.0).then_some(Event::Surface {
            direction,
            weight: value / pdf,
            pdf,
            refracted: false,
        })
    }
}
