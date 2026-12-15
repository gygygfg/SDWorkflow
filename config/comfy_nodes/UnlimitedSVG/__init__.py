from typing_extensions import override

from comfy_api.latest import ComfyExtension, io

from .nodes import UnlimitedSVGImageToSVG, UnlimitedSVGLoader


class UnlimitedSVGExtension(ComfyExtension):
    @override
    async def get_node_list(self) -> list[type[io.ComfyNode]]:
        return [UnlimitedSVGLoader, UnlimitedSVGImageToSVG]


async def comfy_entrypoint() -> UnlimitedSVGExtension:
    return UnlimitedSVGExtension()
