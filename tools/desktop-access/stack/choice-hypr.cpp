// One generated marker, nested Hyprland 0.53.3 only.
#include <hyprland/src/plugins/PluginAPI.hpp>
#include <hyprland/src/render/Renderer.hpp>
#include <hyprland/src/managers/SeatManager.hpp>
#include <GLES3/gl32.h>
#include <unistd.h>
#include <ctime>

APICALL EXPORT std::string PLUGIN_API_VERSION() { return HYPRLAND_API_VERSION; }

// LAST_MOMENT is before endRender runs the queued passes. Read inside the pass.
class Marker : public IPassElement {
  public:
    bool needsLiveBlur() override { return false; }
    bool needsPrecomputeBlur() override { return false; }
    bool undiscardable() override { return true; }
    const char* passName() override { return "Marker"; }
    void draw(const CRegion&) override {
        static int last = -1;
        GLint viewport[4];
        glGetIntegerv(GL_VIEWPORT, viewport);
        if (viewport[2] != 800 || viewport[3] != 600) return;
        GLubyte pixel[4] = {};
        GLint read, draw;
        glGetIntegerv(GL_READ_FRAMEBUFFER_BINDING, &read);
        glGetIntegerv(GL_DRAW_FRAMEBUFFER_BINDING, &draw);
        glBindFramebuffer(GL_READ_FRAMEBUFFER, draw);
        glReadPixels(400, 300, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, pixel);
        glBindFramebuffer(GL_READ_FRAMEBUFFER, read);
        if (glGetError() != GL_NO_ERROR) return;
        if (!access("paint", F_OK)) {
            GLfloat color[4];
            GLint box[4];
            auto scissor = glIsEnabled(GL_SCISSOR_TEST);
            glGetFloatv(GL_COLOR_CLEAR_VALUE, color);
            glGetIntegerv(GL_SCISSOR_BOX, box);
            glEnable(GL_SCISSOR_TEST);
            glScissor(390, 290, 20, 20);
            glClearColor(1, 0, 0, 1);
            glClear(GL_COLOR_BUFFER_BIT);
            glClearColor(color[0], color[1], color[2], color[3]);
            glScissor(box[0], box[1], box[2], box[3]);
            if (!scissor) glDisable(GL_SCISSOR_TEST);
            fprintf(stderr, "clean %d\n", pixel[1]);
        }
        if (last == pixel[1] || (pixel[1] != 0 && pixel[1] != 255)) return;
        last = pixel[1];
        timespec t;
        clock_gettime(CLOCK_MONOTONIC, &t);
        int x = last ? 600 : 200;
        auto result = HyprlandAPI::invokeHyprctlCommand("dispatch", "movecursor " + std::to_string(x) + " 300");
        g_pSeatManager->sendPointerFrame();
        fprintf(stderr, "match %ld %d %s\n", t.tv_sec*1000000000L+t.tv_nsec, x, result.c_str());
    }
};

static SP<HOOK_CALLBACK_FN> render;
APICALL EXPORT PLUGIN_DESCRIPTION_INFO PLUGIN_INIT(HANDLE handle) {
    render = HyprlandAPI::registerCallbackDynamic(handle, "render",
        [](void*, SCallbackInfo&, std::any data) {
            if (std::any_cast<eRenderStage>(data) != RENDER_LAST_MOMENT || access("armed", F_OK)) return;
            g_pHyprRenderer->m_renderPass.add(makeUnique<Marker>());
        });
    return {"choice","Marker probe","Ghost","1"};
}
APICALL EXPORT void PLUGIN_EXIT() { render.reset(); }
