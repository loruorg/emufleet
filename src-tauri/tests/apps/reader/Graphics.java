package com.emufleet.reader;

import android.opengl.EGL14;
import android.opengl.EGLConfig;
import android.opengl.EGLContext;
import android.opengl.EGLDisplay;
import android.opengl.EGLSurface;
import android.opengl.GLES20;
import android.opengl.GLES30;
import android.opengl.GLES31;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

/** What the graphics driver says about itself, from a context without a window. */
final class Graphics {
    static final class Fact {
        final String path;
        final Object value;

        Fact(String path, Object value) {
            this.path = path;
            this.value = value;
        }
    }

    static List<Fact> read() throws JSONException {
        EGLDisplay display = EGL14.eglGetDisplay(EGL14.EGL_DEFAULT_DISPLAY);
        int[] version = new int[2];
        EGL14.eglInitialize(display, version, 0, version, 1);
        int[] wanted = {EGL14.EGL_RENDERABLE_TYPE, EGL14.EGL_OPENGL_ES2_BIT, EGL14.EGL_SURFACE_TYPE,
            EGL14.EGL_PBUFFER_BIT, EGL14.EGL_NONE};
        EGLConfig[] configs = new EGLConfig[1];
        int[] count = new int[1];
        EGL14.eglChooseConfig(display, wanted, 0, configs, 0, 1, count, 0);
        EGLContext context = EGL14.eglCreateContext(display, configs[0], EGL14.EGL_NO_CONTEXT,
                new int[] {EGL14.EGL_CONTEXT_CLIENT_VERSION, 3, EGL14.EGL_NONE}, 0);
        EGLSurface surface = EGL14.eglCreatePbufferSurface(display, configs[0],
                new int[] {EGL14.EGL_WIDTH, 1, EGL14.EGL_HEIGHT, 1, EGL14.EGL_NONE}, 0);
        EGL14.eglMakeCurrent(display, surface, surface, context);
        List<Fact> facts = new ArrayList<>();
        facts.add(new Fact("graphics.egl_vendor", EGL14.eglQueryString(display, EGL14.EGL_VENDOR)));
        facts.add(new Fact("graphics.egl_version", EGL14.eglQueryString(display, EGL14.EGL_VERSION)));
        facts.add(new Fact("graphics.egl_extensions", words(EGL14.eglQueryString(display, EGL14.EGL_EXTENSIONS))));
        facts.add(new Fact("graphics.vendor", GLES20.glGetString(GLES20.GL_VENDOR)));
        facts.add(new Fact("graphics.renderer", GLES20.glGetString(GLES20.GL_RENDERER)));
        facts.add(new Fact("graphics.version", GLES20.glGetString(GLES20.GL_VERSION)));
        facts.add(new Fact("graphics.extensions", words(GLES20.glGetString(GLES20.GL_EXTENSIONS))));
        facts.add(new Fact("graphics.limits", limits()));
        EGL14.eglMakeCurrent(display, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_CONTEXT);
        EGL14.eglDestroySurface(display, surface);
        EGL14.eglDestroyContext(display, context);
        return facts;
    }

    private static JSONObject limits() throws JSONException {
        Object[][] names = {
            {"GL_MAX_TEXTURE_SIZE", GLES20.GL_MAX_TEXTURE_SIZE},
            {"GL_MAX_CUBE_MAP_TEXTURE_SIZE", GLES20.GL_MAX_CUBE_MAP_TEXTURE_SIZE},
            {"GL_MAX_RENDERBUFFER_SIZE", GLES20.GL_MAX_RENDERBUFFER_SIZE},
            {"GL_MAX_VERTEX_ATTRIBS", GLES20.GL_MAX_VERTEX_ATTRIBS},
            {"GL_MAX_VERTEX_UNIFORM_VECTORS", GLES20.GL_MAX_VERTEX_UNIFORM_VECTORS},
            {"GL_MAX_FRAGMENT_UNIFORM_VECTORS", GLES20.GL_MAX_FRAGMENT_UNIFORM_VECTORS},
            {"GL_MAX_VARYING_VECTORS", GLES20.GL_MAX_VARYING_VECTORS},
            {"GL_MAX_TEXTURE_IMAGE_UNITS", GLES20.GL_MAX_TEXTURE_IMAGE_UNITS},
            {"GL_MAX_VERTEX_TEXTURE_IMAGE_UNITS", GLES20.GL_MAX_VERTEX_TEXTURE_IMAGE_UNITS},
            {"GL_MAX_COMBINED_TEXTURE_IMAGE_UNITS", GLES20.GL_MAX_COMBINED_TEXTURE_IMAGE_UNITS},
            {"GL_MAX_3D_TEXTURE_SIZE", GLES30.GL_MAX_3D_TEXTURE_SIZE},
            {"GL_MAX_ARRAY_TEXTURE_LAYERS", GLES30.GL_MAX_ARRAY_TEXTURE_LAYERS},
            {"GL_MAX_COLOR_ATTACHMENTS", GLES30.GL_MAX_COLOR_ATTACHMENTS},
            {"GL_MAX_DRAW_BUFFERS", GLES30.GL_MAX_DRAW_BUFFERS},
            {"GL_MAX_SAMPLES", GLES30.GL_MAX_SAMPLES},
            {"GL_MAX_UNIFORM_BLOCK_SIZE", GLES30.GL_MAX_UNIFORM_BLOCK_SIZE},
            {"GL_MAX_UNIFORM_BUFFER_BINDINGS", GLES30.GL_MAX_UNIFORM_BUFFER_BINDINGS},
            {"GL_MAX_COMPUTE_WORK_GROUP_INVOCATIONS", GLES31.GL_MAX_COMPUTE_WORK_GROUP_INVOCATIONS},
        };
        JSONObject all = new JSONObject();
        int[] value = new int[1];
        for (Object[] name : names) {
            GLES20.glGetIntegerv((Integer) name[1], value, 0);
            all.put((String) name[0], value[0]);
        }
        return all;
    }

    private static JSONArray words(String text) {
        return new JSONArray(Arrays.asList(text.trim().split(" ")));
    }

    private Graphics() {}
}
