"""Two programs with components of other classes, used by several test modules."""
from rig import Rig


class Scenes(Rig):
    SCENE = """  (component [size (slider 0.5 0.1 2.0)]
    (let [spin (td/constantCHOP :id "spin")
          stage (component :class containerCOMP :w WIDTH
                  (let [cam (td/cameraCOMP :id "cam" :tz 5.0)
                        ball (component :class geometryCOMP :scale lift :ry (channel spin 0) :tx SHIFT [lift (slider 1.0 0.0 2.0)]
                               (td/sphereSOP :id "shape" :radx size))
                        view (td/renderTOP :id "view" :camera (ref cam) :geometry (ref ball))]
                    {:view view :ball ball}))
          look (td/nullTOP :id "look" :inputs [(get stage :view)])]
      (outputs :image look)))"""

    def scene(self, width="640", shift="0.0"):
        self.source(self.SCENE.replace("WIDTH", width).replace("SHIFT", shift))

    DRAWN = """  (let [cam (td/cameraCOMP :id "cam")
          ball (component :class geometryCOMP %s
                 (let [k (td/constantCHOP :id "k" :const0value %s :flags %s) s (td/sphereSOP :id "shape" :flags {%s})] {:k k :s s}))
          view (td/renderTOP :id "view" :camera (ref cam) :geometry (ref ball))]
      (outputs :image view))"""

    def drawn(self, options=":initial :empty", value="1.0", k="{:viewer true}", shape=":render true :display true"):
        self.source(self.DRAWN % (options, value, k, shape))
