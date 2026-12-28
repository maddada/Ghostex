//! `diagrams-maths-check <library>` loads the built library as the desktop does
//! (apps/desktop/src/app/drawings.rs) and draws one diagram and one formula with it.

#[allow(dead_code)]
#[path = "lib.rs"]
mod library;

use library::{DRAWINGS_ABI, DRAWN, Reply};

fn main() {
    let path = std::env::args()
        .nth(1)
        .expect("usage: diagrams-maths-check <library>");
    // SAFETY: the library was just built from src/lib.rs, whose signatures these are.
    unsafe {
        let library = libloading::Library::new(&path).expect("the library loads");
        let abi: libloading::Symbol<unsafe extern "C" fn() -> u32> =
            library.get(b"ghostex_drawings_abi\0").unwrap();
        assert_eq!(abi(), DRAWINGS_ABI);
        let diagram: libloading::Symbol<unsafe extern "C" fn(*const u8, usize, bool) -> Reply> =
            library.get(b"ghostex_draw_diagram\0").unwrap();
        let formula: libloading::Symbol<
            unsafe extern "C" fn(*const u8, usize, f32, f32, f32) -> Reply,
        > = library.get(b"ghostex_draw_formula\0").unwrap();
        let free: libloading::Symbol<unsafe extern "C" fn(*mut u8, usize)> =
            library.get(b"ghostex_drawing_free\0").unwrap();
        let bytes = |reply: &Reply| std::slice::from_raw_parts(reply.bytes, reply.len).to_vec();

        let source = "flowchart LR\n  A[Start] --> B{Ready?}\n  B -->|yes| C[Go]";
        let drawn = diagram(source.as_ptr(), source.len(), false);
        let svg = String::from_utf8(bytes(&drawn)).unwrap();
        assert!(
            drawn.outcome == DRAWN && svg.contains("<svg") && svg.contains("Ready?"),
            "{svg}"
        );
        free(drawn.bytes, drawn.len);

        let latex = r"\frac{a^2 + b^2}{\sqrt{x}} = \sum_{i=0}^{n} c_i";
        let drawn = formula(latex.as_ptr(), latex.len(), 20.0, 2.0, 2.0);
        let mask = bytes(&drawn);
        assert_eq!(drawn.outcome, DRAWN, "{}", String::from_utf8_lossy(&mask));
        assert_eq!(mask.len(), drawn.width as usize * drawn.height as usize);
        assert!(drawn.baseline > 2.0 && mask.iter().any(|dark| *dark > 200));
        free(drawn.bytes, drawn.len);

        let refused = formula(b"\\frac{".as_ptr(), 6, 20.0, 2.0, 2.0);
        assert_ne!(refused.outcome, DRAWN);
        free(refused.bytes, refused.len);
    }
    println!("{path}: a diagram and a formula were drawn");
}
