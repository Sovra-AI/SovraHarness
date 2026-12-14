"""Call one observed Development MCP operation against an isolated test app."""

import argparse
import asyncio
import base64
import json
import os
from pathlib import Path

from mcp import ClientSession, StdioServerParameters
from mcp.client.stdio import stdio_client


async def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--data-dir", type=Path, required=True)
    parser.add_argument("--tool", required=True)
    parser.add_argument("--arguments", default="{}")
    parser.add_argument("--private-input", type=Path)
    parser.add_argument("--private-field")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    arguments = json.loads(args.arguments)
    if args.private_input:
        if args.tool != "sovra_type" or not args.private_field:
            raise ValueError("Private input is only supported for an observed typing action")
        arguments = {"text": json.loads(args.private_input.read_text())[args.private_field]}
    environment = dict(os.environ, SOVRA_DEV="1", SOVRA_DATA_DIR=str(args.data_dir.resolve()))
    server = StdioServerParameters(
        command=str(args.binary.resolve()), args=["--development-mcp"], env=environment
    )
    async with stdio_client(server) as (read, write):
        async with ClientSession(read, write) as session:
            await session.initialize()
            result = await session.call_tool(args.tool, arguments)
            output = []
            for block in result.content:
                if block.type == "text":
                    output.append(block.text)
                elif block.type == "image":
                    image = args.output.with_suffix(".png")
                    image.write_bytes(base64.b64decode(block.data))
                    image.chmod(0o600)
                    output.append("Screenshot saved: " + str(image))
            args.output.write_text("\n".join(output))
            args.output.chmod(0o600)
            print("\n".join(output))
            if result.isError:
                raise SystemExit(1)


if __name__ == "__main__":
    asyncio.run(main())
