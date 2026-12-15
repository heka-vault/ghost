"""A temporary engine registered only with the private daemon."""

import gi

gi.require_version("IBus", "1.0")
from gi.repository import IBus  # noqa: E402


class Engine(IBus.Engine):
    current = None

    def do_focus_in(self):
        Engine.current = self
        self.get_surrounding_text()

    def do_focus_out(self):
        if Engine.current is self:
            Engine.current = None

    def do_set_content_type(self, purpose, hints):
        print("purpose", purpose, hints)

    def do_process_key_event(self, *args):
        return False


def register(pump):
    IBus.init()
    bus = IBus.Bus()
    assert bus.is_connected()
    factory = IBus.Factory.new(bus.get_connection())
    factory.add_engine("ghostlab", Engine.__gtype__)
    name = "org.freedesktop.IBus.GhostLab"
    component = IBus.Component.new(name, "Synthetic", "1", "MIT", "lab", "", "", "")
    component.add_engine(
        IBus.EngineDesc.new("ghostlab", "Synthetic", "en", "Synthetic", "MIT", "lab", "", "default")
    )
    assert bus.register_component(component)
    old = bus.get_global_engine()

    def switch(name):
        bus.set_global_engine_async(
            name,
            2000,
            None,
            lambda b, r, *_: print("switch", name, b.set_global_engine_async_finish(r)),
        )
        pump(0.5)
        print("active", bus.get_global_engine().get_name(), flush=True)

    if not old:
        switch("xkb:us::eng")
        old = bus.get_global_engine()
    switch("ghostlab")

    def restore():
        if old:
            switch(old.get_name())
        factory.destroy()

    return restore


def test(state, blur):
    engine = Engine.current
    if engine is None:
        print("no focus")
        return

    def surrounding():
        text, pos, anchor = engine.get_surrounding_text()
        print("surrounding", text.get_text(), pos, anchor)

    surrounding()
    engine.commit_text(IBus.Text.new_from_string("試🙂"))
    state("commit")
    surrounding()
    engine.delete_surrounding_text(-1, 1)
    state("delete")
    engine.update_preedit_text_with_mode(
        IBus.Text.new_from_string("draft"), 5, True, IBus.PreeditFocusMode.CLEAR
    )
    state("preedit")
    blur()
    state("blur")
