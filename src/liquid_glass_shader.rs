use glow::HasContext;
use slint::{GraphicsAPI, RenderingState};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::Arc;
use std::time::Instant;

pub struct ShaderUniforms {
    pub dark_mode: AtomicBool,
    pub theme_preset: AtomicI32,
    pub accent_index: AtomicI32,
}

impl ShaderUniforms {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            dark_mode: AtomicBool::new(false),
            theme_preset: AtomicI32::new(0),
            accent_index: AtomicI32::new(0),
        })
    }
}

struct GlShaderState {
    gl: glow::Context,
    program: glow::Program,
    vao: glow::VertexArray,
    u_time: Option<glow::UniformLocation>,
    u_dark: Option<glow::UniformLocation>,
    u_oled: Option<glow::UniformLocation>,
    u_accent: Option<glow::UniformLocation>,
    start: Instant,
}

unsafe fn compile_shader(gl: &glow::Context, kind: u32, src: &str) -> Result<glow::Shader, String> {
    let shader = gl.create_shader(kind)?;
    gl.shader_source(shader, src);
    gl.compile_shader(shader);
    if !gl.get_shader_compile_status(shader) {
        let log = gl.get_shader_info_log(shader);
        gl.delete_shader(shader);
        return Err(log);
    }
    Ok(shader)
}

unsafe fn init_gl(gl: glow::Context) -> Result<GlShaderState, String> {
    let ver = gl.get_parameter_string(glow::VERSION);
    let is_gles = ver.contains("OpenGL ES");
    let header = if is_gles {
        "#version 300 es\nprecision highp float;\n"
    } else {
        "#version 330 core\n"
    };

    let vert_src = format!(
        "{header}
out vec2 v_uv;
void main() {{
    vec2 pos = vec2(float((gl_VertexID & 1) << 2) - 1.0, float((gl_VertexID & 2) << 1) - 1.0);
    v_uv = pos * 0.5 + 0.5;
    gl_Position = vec4(pos, 0.0, 1.0);
}}"
    );

    let frag_src = format!(
        "{header}
in vec2 v_uv;
out vec4 fragColor;
uniform float u_time;
uniform float u_dark;
uniform float u_oled;
uniform vec3 u_accent;

float hash(vec2 p) {{
    return fract(sin(dot(p, vec2(127.1, 311.7))) * 43758.5453123);
}}

float noise(vec2 p) {{
    vec2 i = floor(p);
    vec2 f = fract(p);
    vec2 u = f * f * (3.0 - 2.0 * f);
    return mix(
        mix(hash(i + vec2(0.0, 0.0)), hash(i + vec2(1.0, 0.0)), u.x),
        mix(hash(i + vec2(0.0, 1.0)), hash(i + vec2(1.0, 1.0)), u.x),
        u.y
    );
}}

void main() {{
    vec2 uv = v_uv;
    float t = u_time * 0.18;

    // Liquid glass optical caustic flow
    float n1 = noise(uv * 3.2 + vec2(t, -t * 0.7));
    float n2 = noise(uv * 5.5 - vec2(t * 0.6, t * 0.9) + n1 * 0.65);
    float caustic = smoothstep(0.32, 0.88, n2);

    // Ambient refraction orbs
    vec2 p1 = vec2(0.18 + 0.05 * sin(t), 0.82 + 0.04 * cos(t * 0.8));
    vec2 p2 = vec2(0.84 + 0.05 * cos(t * 0.9), 0.22 + 0.05 * sin(t * 1.1));
    float orb1 = exp(-dot(uv - p1, uv - p1) * 5.2);
    float orb2 = exp(-dot(uv - p2, uv - p2) * 4.5);

    vec3 light_base = vec3(0.925, 0.945, 0.972);
    vec3 dark_base  = mix(vec3(0.048, 0.056, 0.078), vec3(0.008, 0.010, 0.014), u_oled);
    vec3 base = mix(light_base, dark_base, u_dark);

    vec3 sec_tint = mix(vec3(0.06, 0.65, 0.92), vec3(0.50, 0.55, 0.97), u_dark);
    vec3 glow_col = base
        + u_accent * (orb1 * mix(0.18, 0.24, u_dark))
        + sec_tint * (orb2 * mix(0.14, 0.20, u_dark))
        + mix(vec3(1.0), u_accent, 0.35) * (caustic * mix(0.05, 0.07, u_dark));

    fragColor = vec4(clamp(glow_col, 0.0, 1.0), 1.0);
}}"
    );

    let vs = compile_shader(&gl, glow::VERTEX_SHADER, &vert_src)?;
    let fs = compile_shader(&gl, glow::FRAGMENT_SHADER, &frag_src)?;
    let program = gl.create_program()?;
    gl.attach_shader(program, vs);
    gl.attach_shader(program, fs);
    gl.link_program(program);
    gl.delete_shader(vs);
    gl.delete_shader(fs);
    if !gl.get_program_link_status(program) {
        let log = gl.get_program_info_log(program);
        gl.delete_program(program);
        return Err(log);
    }

    let vao = gl.create_vertex_array()?;
    let u_time = gl.get_uniform_location(program, "u_time");
    let u_dark = gl.get_uniform_location(program, "u_dark");
    let u_oled = gl.get_uniform_location(program, "u_oled");
    let u_accent = gl.get_uniform_location(program, "u_accent");

    Ok(GlShaderState {
        gl,
        program,
        vao,
        u_time,
        u_dark,
        u_oled,
        u_accent,
        start: Instant::now(),
    })
}

fn accent_rgb(idx: i32, dark: bool) -> [f32; 3] {
    match idx {
        1 => [0.024, 0.714, 0.831],
        2 => [0.545, 0.361, 0.965],
        3 => [0.063, 0.725, 0.506],
        4 => [0.957, 0.247, 0.369],
        _ => {
            if dark {
                [0.220, 0.741, 0.973]
            } else {
                [0.145, 0.388, 0.922]
            }
        }
    }
}

pub fn attach_liquid_glass_shader(window: &slint::Window, uniforms: Arc<ShaderUniforms>) {
    let gl_state: Rc<RefCell<Option<GlShaderState>>> = Rc::new(RefCell::new(None));
    let gl_cleanup = Rc::clone(&gl_state);

    let _ = window.set_rendering_notifier(move |state, graphics_api| match state {
        RenderingState::RenderingSetup => {
            if let GraphicsAPI::NativeOpenGL { get_proc_address } = graphics_api {
                unsafe {
                    let gl = glow::Context::from_loader_function_cstr(|name| {
                        get_proc_address(name)
                    });
                    if let Ok(st) = init_gl(gl) {
                        *gl_state.borrow_mut() = Some(st);
                    }
                }
            }
        }
        RenderingState::BeforeRendering => {
            if let Some(st) = gl_state.borrow().as_ref() {
                unsafe {
                    let prev_prog = st.gl.get_parameter_i32(glow::CURRENT_PROGRAM);
                    let prev_vao = st.gl.get_parameter_i32(glow::VERTEX_ARRAY_BINDING);
                    let depth_was_enabled = st.gl.is_enabled(glow::DEPTH_TEST);
                    st.gl.disable(glow::DEPTH_TEST);

                    st.gl.use_program(Some(st.program));
                    st.gl.bind_vertex_array(Some(st.vao));

                    let dark = uniforms.dark_mode.load(Ordering::Relaxed);
                    let preset = uniforms.theme_preset.load(Ordering::Relaxed);
                    let acc = accent_rgb(uniforms.accent_index.load(Ordering::Relaxed), dark);

                    if let Some(loc) = &st.u_time {
                        st.gl.uniform_1_f32(Some(loc), st.start.elapsed().as_secs_f32());
                    }
                    if let Some(loc) = &st.u_dark {
                        st.gl.uniform_1_f32(Some(loc), if dark { 1.0 } else { 0.0 });
                    }
                    if let Some(loc) = &st.u_oled {
                        st.gl.uniform_1_f32(Some(loc), if preset == 2 { 1.0 } else { 0.0 });
                    }
                    if let Some(loc) = &st.u_accent {
                        st.gl.uniform_3_f32(Some(loc), acc[0], acc[1], acc[2]);
                    }

                    st.gl.draw_arrays(glow::TRIANGLES, 0, 3);

                    if depth_was_enabled {
                        st.gl.enable(glow::DEPTH_TEST);
                    }
                    if prev_vao > 0 {
                        if let Some(nz) = std::num::NonZeroU32::new(prev_vao as u32) {
                            st.gl.bind_vertex_array(Some(glow::NativeVertexArray(nz)));
                        }
                    } else {
                        st.gl.bind_vertex_array(None);
                    }
                    if prev_prog > 0 {
                        if let Some(nz) = std::num::NonZeroU32::new(prev_prog as u32) {
                            st.gl.use_program(Some(glow::NativeProgram(nz)));
                        }
                    } else {
                        st.gl.use_program(None);
                    }
                }
            }
        }
        RenderingState::RenderingTeardown => {
            if let Some(st) = gl_cleanup.borrow_mut().take() {
                unsafe {
                    st.gl.delete_program(st.program);
                    st.gl.delete_vertex_array(st.vao);
                }
            }
        }
        _ => {}
    });
}
