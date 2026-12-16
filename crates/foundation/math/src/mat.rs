use super::*;
/// Column-major 4x4 matrix.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mat4 {
    pub cols: [[f32; 4]; 4],
}

impl Mat4 {
    pub const IDENTITY: Self = Self {
        cols: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
    };

    pub fn from_cols(c0: [f32; 4], c1: [f32; 4], c2: [f32; 4], c3: [f32; 4]) -> Self {
        Self {
            cols: [c0, c1, c2, c3],
        }
    }

    pub fn translation(v: Vec3) -> Self {
        Self::from_cols(
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [v.x, v.y, v.z, 1.0],
        )
    }

    pub fn scale(v: Vec3) -> Self {
        Self::from_cols(
            [v.x, 0.0, 0.0, 0.0],
            [0.0, v.y, 0.0, 0.0],
            [0.0, 0.0, v.z, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        )
    }

    pub fn rotation_x(rad: f32) -> Self {
        let (s, c) = rad.sin_cos();
        Self::from_cols(
            [1.0, 0.0, 0.0, 0.0],
            [0.0, c, s, 0.0],
            [0.0, -s, c, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        )
    }

    pub fn rotation_y(rad: f32) -> Self {
        let (s, c) = rad.sin_cos();
        Self::from_cols(
            [c, 0.0, -s, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [s, 0.0, c, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        )
    }

    pub fn rotation_z(rad: f32) -> Self {
        let (s, c) = rad.sin_cos();
        Self::from_cols(
            [c, s, 0.0, 0.0],
            [-s, c, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        )
    }

    /// Default XYZ Euler order in degrees: R = Rz * Ry * Rx
    pub fn from_euler_xyz_deg(deg: Vec3) -> Self {
        let rx = Self::rotation_x(deg.x.to_radians());
        let ry = Self::rotation_y(deg.y.to_radians());
        let rz = Self::rotation_z(deg.z.to_radians());
        rz * ry * rx
    }

    pub fn compose_trs(location: Vec3, rotation_deg: Vec3, scale: Vec3) -> Self {
        Self::translation(location) * Self::from_euler_xyz_deg(rotation_deg) * Self::scale(scale)
    }

    /// Fallibly decomposes an affine matrix into `(location, rotation_deg, scale)` matching
    /// `Self::compose_trs` (`T * Rz * Ry * Rx * S`), verifying recomposition within `tolerance`.
    /// Rejects non-finite matrices, zero-scale/singular axes, and shear that local TRS cannot represent.
    pub fn try_decompose_trs(&self, tolerance: f32) -> Result<(Vec3, Vec3, Vec3), String> {
        let m = &self.cols;
        if m.iter().flatten().any(|v| !v.is_finite()) {
            return Err("Transform matrix contains non-finite values".into());
        }
        if m[0][3].abs() > 1e-4
            || m[1][3].abs() > 1e-4
            || m[2][3].abs() > 1e-4
            || (m[3][3] - 1.0).abs() > 1e-4
        {
            return Err("Transform matrix is not affine".into());
        }

        let location = Vec3::new(m[3][0], m[3][1], m[3][2]);
        let c0 = Vec3::new(m[0][0], m[0][1], m[0][2]);
        let c1 = Vec3::new(m[1][0], m[1][1], m[1][2]);
        let c2 = Vec3::new(m[2][0], m[2][1], m[2][2]);

        let mut sx = c0.length();
        let sy = c1.length();
        let sz = c2.length();
        if sx < 1e-6 || sy < 1e-6 || sz < 1e-6 {
            return Err("Cannot preserve world transform with zero-scale axis".into());
        }

        let det3 = c0.dot(c1.cross(c2));
        if det3 < 0.0 {
            sx = -sx;
        }
        let scale = Vec3::new(sx, sy, sz);

        let r0 = c0 / sx;
        let r1 = c1 / sy;
        let r2 = c2 / sz;

        // R = Rz * Ry * Rx => r0.z = -sin(ry), r1.z = cos(ry)*sin(rx), r2.z = cos(ry)*cos(rx),
        // r0.y = sin(rz)*cos(ry), r0.x = cos(rz)*cos(ry)
        let sin_y = (-r0.z).clamp(-1.0, 1.0);
        let ry = sin_y.asin();
        let (rx, rz) = if sin_y.abs() < 0.99999 {
            (r1.z.atan2(r2.z), r0.y.atan2(r0.x))
        } else {
            (0.0, (-r1.x).atan2(r1.y))
        };
        let rotation_deg = Vec3::new(rx.to_degrees(), ry.to_degrees(), rz.to_degrees());

        let recomposed = Self::compose_trs(location, rotation_deg, scale);
        let scale_bound = sx.abs().max(sy.abs()).max(sz.abs()).max(1.0);
        let eps = tolerance.max(1e-6) * scale_bound;
        let mut max_err = 0.0f32;
        for c in 0..4 {
            for r in 0..4 {
                max_err = max_err.max((m[c][r] - recomposed.cols[c][r]).abs());
            }
        }
        if max_err > eps {
            return Err(format!(
                "Reparenting would introduce shear (error {max_err:.5} > {eps:.5}) that local TRS cannot represent; apply transforms or clear parent non-uniform scale first"
            ));
        }

        Ok((location, rotation_deg, scale))
    }

    pub fn transform_point(&self, p: Vec3) -> Vec3 {
        let v = *self * Vec4::new(p.x, p.y, p.z, 1.0);
        if v.w.abs() > 1e-12 {
            v.xyz() / v.w
        } else {
            v.xyz()
        }
    }

    pub fn transform_vector(&self, v: Vec3) -> Vec3 {
        (*self * Vec4::new(v.x, v.y, v.z, 0.0)).xyz()
    }

    pub fn transform_normal(&self, n: Vec3) -> Vec3 {
        let inv = self.inverse().unwrap_or(Self::IDENTITY);
        let inv_t = inv.transpose();
        inv_t.transform_vector(n).normalized()
    }

    pub fn transpose(&self) -> Self {
        let m = &self.cols;
        Self::from_cols(
            [m[0][0], m[1][0], m[2][0], m[3][0]],
            [m[0][1], m[1][1], m[2][1], m[3][1]],
            [m[0][2], m[1][2], m[2][2], m[3][2]],
            [m[0][3], m[1][3], m[2][3], m[3][3]],
        )
    }

    pub fn look_at_rh(eye: Vec3, target: Vec3, up: Vec3) -> Self {
        let f = (target - eye).normalized_or(Vec3::Y);
        let s = f.cross(up).normalized_or(Vec3::X);
        let u = s.cross(f);
        Self::from_cols(
            [s.x, u.x, -f.x, 0.0],
            [s.y, u.y, -f.y, 0.0],
            [s.z, u.z, -f.z, 0.0],
            [-s.dot(eye), -u.dot(eye), f.dot(eye), 1.0],
        )
    }

    pub fn perspective_rh(fov_y_rad: f32, aspect: f32, near: f32, far: f32) -> Self {
        let f = 1.0 / (0.5 * fov_y_rad).tan();
        let nf = 1.0 / (near - far);
        Self::from_cols(
            [f / aspect, 0.0, 0.0, 0.0],
            [0.0, f, 0.0, 0.0],
            [0.0, 0.0, (far + near) * nf, -1.0],
            [0.0, 0.0, 2.0 * far * near * nf, 0.0],
        )
    }

    pub fn orthographic_rh(half_w: f32, half_h: f32, near: f32, far: f32) -> Self {
        let nf = 1.0 / (near - far);
        Self::from_cols(
            [1.0 / half_w, 0.0, 0.0, 0.0],
            [0.0, 1.0 / half_h, 0.0, 0.0],
            [0.0, 0.0, 2.0 * nf, 0.0],
            [0.0, 0.0, (far + near) * nf, 1.0],
        )
    }

    pub fn inverse(&self) -> Option<Self> {
        let m = &self.cols;
        let a00 = m[0][0];
        let a01 = m[0][1];
        let a02 = m[0][2];
        let a03 = m[0][3];
        let a10 = m[1][0];
        let a11 = m[1][1];
        let a12 = m[1][2];
        let a13 = m[1][3];
        let a20 = m[2][0];
        let a21 = m[2][1];
        let a22 = m[2][2];
        let a23 = m[2][3];
        let a30 = m[3][0];
        let a31 = m[3][1];
        let a32 = m[3][2];
        let a33 = m[3][3];

        let b00 = a00 * a11 - a01 * a10;
        let b01 = a00 * a12 - a02 * a10;
        let b02 = a00 * a13 - a03 * a10;
        let b03 = a01 * a12 - a02 * a11;
        let b04 = a01 * a13 - a03 * a11;
        let b05 = a02 * a13 - a03 * a12;
        let b06 = a20 * a31 - a21 * a30;
        let b07 = a20 * a32 - a22 * a30;
        let b08 = a20 * a33 - a23 * a30;
        let b09 = a21 * a32 - a22 * a31;
        let b10 = a21 * a33 - a23 * a31;
        let b11 = a22 * a33 - a23 * a32;

        let det = b00 * b11 - b01 * b10 + b02 * b09 + b03 * b08 - b04 * b07 + b05 * b06;
        if det.abs() < 1e-14 {
            return None;
        }
        let inv_det = 1.0 / det;
        Some(Self::from_cols(
            [
                (a11 * b11 - a12 * b10 + a13 * b09) * inv_det,
                (a02 * b10 - a01 * b11 - a03 * b09) * inv_det,
                (a31 * b05 - a32 * b04 + a33 * b03) * inv_det,
                (a22 * b04 - a21 * b05 - a23 * b03) * inv_det,
            ],
            [
                (a12 * b08 - a10 * b11 - a13 * b07) * inv_det,
                (a00 * b11 - a02 * b08 + a03 * b07) * inv_det,
                (a32 * b02 - a30 * b05 - a33 * b01) * inv_det,
                (a20 * b05 - a22 * b02 + a23 * b01) * inv_det,
            ],
            [
                (a10 * b10 - a11 * b08 + a13 * b06) * inv_det,
                (a01 * b08 - a00 * b10 - a03 * b06) * inv_det,
                (a30 * b04 - a31 * b02 + a33 * b00) * inv_det,
                (a21 * b02 - a20 * b04 - a23 * b00) * inv_det,
            ],
            [
                (a11 * b07 - a10 * b09 - a12 * b06) * inv_det,
                (a00 * b09 - a01 * b07 + a02 * b06) * inv_det,
                (a31 * b01 - a30 * b03 - a32 * b00) * inv_det,
                (a20 * b03 - a21 * b01 + a22 * b00) * inv_det,
            ],
        ))
    }
}

impl Mul for Mat4 {
    type Output = Self;
    fn mul(self, rhs: Self) -> Self {
        let mut out = [[0.0f32; 4]; 4];
        for (c, out_col) in out.iter_mut().enumerate() {
            for (r, cell) in out_col.iter_mut().enumerate() {
                *cell = self.cols[0][r] * rhs.cols[c][0]
                    + self.cols[1][r] * rhs.cols[c][1]
                    + self.cols[2][r] * rhs.cols[c][2]
                    + self.cols[3][r] * rhs.cols[c][3];
            }
        }
        Self { cols: out }
    }
}

impl Mul<Vec4> for Mat4 {
    type Output = Vec4;
    fn mul(self, v: Vec4) -> Vec4 {
        Vec4::new(
            self.cols[0][0] * v.x
                + self.cols[1][0] * v.y
                + self.cols[2][0] * v.z
                + self.cols[3][0] * v.w,
            self.cols[0][1] * v.x
                + self.cols[1][1] * v.y
                + self.cols[2][1] * v.z
                + self.cols[3][1] * v.w,
            self.cols[0][2] * v.x
                + self.cols[1][2] * v.y
                + self.cols[2][2] * v.z
                + self.cols[3][2] * v.w,
            self.cols[0][3] * v.x
                + self.cols[1][3] * v.y
                + self.cols[2][3] * v.z
                + self.cols[3][3] * v.w,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn try_decompose_trs_round_trips_and_rejects_shear_or_zero_scale() {
        let cases = [
            (
                Vec3::new(1.5, -2.25, 3.0),
                Vec3::new(25.0, -40.0, 110.0),
                Vec3::new(1.0, 2.0, 0.5),
            ),
            (
                Vec3::new(0.0, 4.0, -1.0),
                Vec3::new(0.0, 90.0, 35.0),
                Vec3::new(-1.5, 1.0, 2.0),
            ),
        ];
        for (loc, rot, scl) in cases {
            let m = Mat4::compose_trs(loc, rot, scl);
            let (dl, dr, ds) = m.try_decompose_trs(1e-3).expect("valid TRS");
            let recomposed = Mat4::compose_trs(dl, dr, ds);
            for c in 0..4 {
                for r in 0..4 {
                    assert!(
                        (m.cols[c][r] - recomposed.cols[c][r]).abs() < 1e-4,
                        "mismatch at [{c}][{r}]"
                    );
                }
            }
        }

        // Zero scale fails
        let zero = Mat4::compose_trs(Vec3::ZERO, Vec3::ZERO, Vec3::new(1.0, 0.0, 1.0));
        assert!(zero.try_decompose_trs(1e-3).is_err());

        // Rotated child under non-uniformly scaled parent produces shear and fails
        let parent = Mat4::compose_trs(Vec3::ZERO, Vec3::ZERO, Vec3::new(2.0, 1.0, 1.0));
        let child = Mat4::compose_trs(Vec3::ZERO, Vec3::new(0.0, 0.0, 45.0), Vec3::ONE);
        let sheared = parent.inverse().unwrap() * child;
        assert!(sheared.try_decompose_trs(1e-3).is_err());
    }
}
