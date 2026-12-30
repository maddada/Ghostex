package netlab;

import java.io.*;
import java.util.*;
import java.util.zip.*;
import org.jetbrains.org.objectweb.asm.*;

/**
 * Makes a copy of the SDK's android.jar whose methods answer null, 0 or false instead of throwing "Stub!", the way
 * Android's own unit tests do (`returnDefaultValues`). What the connection code really needs is in ../../runtime.
 */
public final class MockAndroid {
  public static void main(String[] args) throws Exception {
    try (ZipFile in = new ZipFile(args[0]); ZipOutputStream out = new ZipOutputStream(new BufferedOutputStream(new FileOutputStream(args[1])))) {
      out.setLevel(1);
      Enumeration<? extends ZipEntry> entries = in.entries();
      while (entries.hasMoreElements()) {
        ZipEntry entry = entries.nextElement();
        // The JVM has java.* itself; the real org.json is on the class path.
        String name = entry.getName();
        if (!name.endsWith(".class") || name.startsWith("java/") || name.startsWith("javax/") || name.startsWith("org/json/")) continue;
        ClassReader reader = new ClassReader(in.getInputStream(entry).readAllBytes());
        ClassWriter writer = new ClassWriter(0);
        reader.accept(new Quiet(writer), 0);
        out.putNextEntry(new ZipEntry(name));
        out.write(writer.toByteArray());
        out.closeEntry();
      }
    }
  }

  private static final class Quiet extends ClassVisitor {
    private String owner;

    Quiet(ClassVisitor next) { super(Opcodes.API_VERSION, next); }

    @Override public void visit(int version, int access, String name, String signature, String superName, String[] interfaces) {
      owner = name;
      super.visit(version, access, name, signature, superName, interfaces);
    }

    @Override public MethodVisitor visitMethod(int access, String name, String descriptor, String signature, String[] exceptions) {
      MethodVisitor next = super.visitMethod(access, name, descriptor, signature, exceptions);
      boolean service = owner.equals("android/content/Context") && name.equals("getSystemService") && descriptor.startsWith("(Ljava/lang/Class;)");
      return new MethodVisitor(Opcodes.API_VERSION, next) {
        private boolean dropped;

        @Override public void visitCode() {
          super.visitCode();
          if (!service) return;
          mv.visitVarInsn(Opcodes.ALOAD, 1);
          mv.visitMethodInsn(Opcodes.INVOKESTATIC, "netlab/Services", "of", "(Ljava/lang/Class;)Ljava/lang/Object;", false);
          mv.visitInsn(Opcodes.ARETURN);
          dropped = true;
        }

        @Override public void visitTypeInsn(int opcode, String type) {
          if (!dropped && opcode == Opcodes.NEW && type.equals("java/lang/RuntimeException")) {
            dropped = true;
            answer(mv, Type.getReturnType(descriptor));
          } else if (!dropped) super.visitTypeInsn(opcode, type);
        }

        @Override public void visitInsn(int opcode) { if (!dropped) super.visitInsn(opcode); }
        @Override public void visitLdcInsn(Object value) { if (!dropped) super.visitLdcInsn(value); }
        @Override public void visitVarInsn(int opcode, int index) { if (!dropped) super.visitVarInsn(opcode, index); }
        @Override public void visitIntInsn(int opcode, int operand) { if (!dropped) super.visitIntInsn(opcode, operand); }
        @Override public void visitFieldInsn(int opcode, String owner, String name, String type) {
          if (!dropped) super.visitFieldInsn(opcode, owner, name, type);
        }
        @Override public void visitMethodInsn(int opcode, String owner, String name, String type, boolean onInterface) {
          if (!dropped) super.visitMethodInsn(opcode, owner, name, type, onInterface);
        }
        @Override public void visitLineNumber(int line, Label start) { }
        @Override public void visitLocalVariable(String name, String type, String signature, Label start, Label end, int index) { }
        @Override public void visitMaxs(int stack, int locals) { super.visitMaxs(Math.max(stack, 2), locals); }
      };
    }
  }

  private static void answer(MethodVisitor mv, Type type) {
    switch (type.getSort()) {
      case Type.VOID: mv.visitInsn(Opcodes.RETURN); break;
      case Type.LONG: mv.visitInsn(Opcodes.LCONST_0); mv.visitInsn(Opcodes.LRETURN); break;
      case Type.FLOAT: mv.visitInsn(Opcodes.FCONST_0); mv.visitInsn(Opcodes.FRETURN); break;
      case Type.DOUBLE: mv.visitInsn(Opcodes.DCONST_0); mv.visitInsn(Opcodes.DRETURN); break;
      case Type.ARRAY:
      case Type.OBJECT: mv.visitInsn(Opcodes.ACONST_NULL); mv.visitInsn(Opcodes.ARETURN); break;
      default: mv.visitInsn(Opcodes.ICONST_0); mv.visitInsn(Opcodes.IRETURN);
    }
  }
}
