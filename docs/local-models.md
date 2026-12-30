# Local model servers

Keys, catalogs and how a connection is stored are in [Models](models.md).
This page is how a local server is started and which address each preset fills in.

## Another compatible service

Open **Connections**, choose **Another compatible service**, then **Add a compatible service**.
Pick the program's preset. The address stays editable: use the port and API prefix
the server shows. **Save**, then **Check connection**. In **Models**, open **Other services**
and press **Use Model** on an installed chat model.

Each local preset leaves authentication off. If that server requires a key, open
**Show technical options**, set **How the key is sent** to **Bearer API key** or
**x-api-key header**, and paste the key. OpenRouter and Anthropic on the same
row set their own key mode; see [Models](models.md).

## Ollama

Sovra already includes an **Ollama** connection at `http://localhost:11434`.
Install [Ollama](https://docs.ollama.com/quickstart) once. When that connection is
the chat model, or is chosen for another job, opening Sovra checks the server
and starts `ollama serve` if nothing compatible is listening. **Save**,
**Check connection**, **Refresh** in **Models**, **Download** and opening a
model's details do the same. An Ollama connection that is not selected does not
start a server just because Sovra opened.

**Connections** → **An AI on this computer** → **Use an AI on this computer** →
**Set up on this computer** opens **Models** on **On my computer** with the
download form. **Download a model** opens a live browser fetched from
[`ollama.com/library`](https://ollama.com/library) (cached locally so it still
works offline, with **Refresh library** to update). It reads this computer's
memory and graphics card memory, defaults to **Only models that fit this PC**
and **Chat models only**, labels each size as fast on graphics card, runs well,
or tight fit, and marks sizes already installed on your server. Click any size
button to download it, or type any model tag directly below if you are offline
or want a custom tag. Installed Ollama models also show their PC fit on the
list and details panel. Sovra does not install Ollama, and it does not download
weights until you press a download button. A running server does not mean a
model is installed or that the computer has enough memory to load it.

Startup waits up to 30 seconds. A missing executable, a process that exits, a
wrong service on the port, or a server that does not answer produces its own
error. Automatic startup is only for plain HTTP on `localhost`, a loopback IPv4
address, or `::1`, including a custom port. `localhost` is passed to Ollama as
`127.0.0.1`. Remote addresses, HTTPS and a reverse-proxy path stay outside
Sovra. Sovra looks for `ollama` on `PATH` and in common desktop install locations.
A server that was already running stays running when Sovra quits. A server
Sovra started stops with the app.

Sovra loads the chosen model as soon as you begin to write, so the answer does not
wait for it. It does not do that when questions are shared out between several AIs.
Ollama puts a model away again after five minutes without use.

**How much text fits.** Ollama decides how much text a model has room for when it
loads it, and that is often far less than the model can hold: 4,096 tokens on a
graphics card with less than 24 GB
([Ollama: context length](https://docs.ollama.com/context-length)). It drops the
start of a longer request without saying so. Sovra asks the server how much room it
made and leaves out older messages to fit. A server that Sovra starts makes room for
32,768 tokens, unless `OLLAMA_CONTEXT_LENGTH` is set. If you start Ollama yourself,
set it in Ollama's settings. Before the first answer Sovra can only guess how much
room its own instructions and tools take, so it guesses high. From then on it goes by
what the model itself counted, and leaves out nothing that fits. When even your message, Sovra's instructions and its
tools do not fit, Sovra still sends them and writes a warning to its log.

## Other programs

Start the server and load a model in that program first. These presets share one
OpenAI-compatible adapter (`GET /models` and `POST /chat/completions` on the API
base). Only Ollama is started for you. The other programs keep their own model
paths, graphics settings and server switches.

| Preset | Suggested API base | Official setup/API reference |
| --- | --- | --- |
| LM Studio | `http://localhost:1234/v1` | [Server API](https://lmstudio.ai/docs/developer/openai-compat) |
| llama.cpp | `http://localhost:9931/v1` | [llama-server](https://github.com/ggml-org/llama.cpp/blob/master/tools/server/README.md) |
| llama-cpp-python | `http://localhost:8000/v1` | [Server](https://llama-cpp-python.readthedocs.io/en/latest/server/) |
| LocalAI | `http://localhost:8080/v1` | [Quickstart](https://localai.io/docs/basics/getting_started/) |
| Jan | `http://127.0.0.1:1337/v1` | [Local API Server](https://docs.jan.ai/desktop/api-server) |
| GPT4All | `http://127.0.0.1:4891/v1` | [Enable Local API Server](https://docs.gpt4all.io/gpt4all_api_server/home.html) |
| vLLM | `http://localhost:8000/v1` | [Compatible server](https://docs.vllm.ai/en/latest/serving/openai_compatible_server/) |
| SGLang | `http://localhost:30000/v1` | [OpenAI API](https://docs.sglang.io/docs/basic_usage/openai_api_completions) |
| text-generation-webui | `http://localhost:5000/v1` | [API mode](https://github.com/oobabooga/textgen/wiki/12-%E2%80%90-OpenAI-API) |
| KoboldCpp | `http://localhost:5001/v1` | [Server wiki](https://github.com/LostRuins/koboldcpp/wiki) |
| MLX LM | `http://localhost:8080/v1` | [HTTP server](https://github.com/ml-explore/mlx-lm/blob/main/mlx_lm/SERVER.md) |
| MLC LLM | `http://localhost:8000/v1` | [REST server](https://llm.mlc.ai/docs/deploy/rest.html) |
| Docker Model Runner | `http://localhost:12434/engines/v1` | [Enable host TCP access](https://docs.docker.com/ai/model-runner/api-reference/) |
| Lemonade | `http://localhost:13305/v1` | [Server API](https://lemonade-server.ai/docs/api/) |
| Hugging Face TGI | `http://localhost:3000/v1` | [Messages API (1.4+)](https://huggingface.co/docs/text-generation-inference/reference/api_reference) |
| Xinference | `http://localhost:9997/v1` | [Using Xinference](https://inference.readthedocs.io/en/latest/getting_started/using_xinference.html) |

For TGI, the preset uses the documentation’s port-3000 example; match your own
container port mapping. Docker Model Runner needs host TCP access enabled. Older
Lemonade versions may use port 8000 and `/api/v1`; use the API base shown by
your installed version.

**Other OpenAI-compatible server** is for another program or proxy that speaks
the same chat protocol. That covers chat and the model list, not every
server-specific feature. Local presets save `max_tokens` as the reply limit.
GPT4All also turns streaming off, because that server returns a whole reply.
Both are saved with the connection. Under **Show technical options** you can
change **Show the reply as it arrives** and **Use max_tokens for the reply limit**.
Older llama.cpp versions and Docker examples may use port 8080. Tool calling,
images, structured output and embeddings depend on the model and the server.
Sovra keeps only capabilities the server advertises. Set tool parsers and chat
templates in the server when you need them. Program versions change ports, so
the running server's address wins.

## Slow first replies

Local presets start with a 600-second **Wait time (seconds)**, under
**Show technical options**. That number is how long a chat may stay quiet, not
a limit on a turn that is still sending text, reasoning or helper steps. Each
sign of progress starts the wait again. On `localhost`, a loopback IPv4 address
or `::1`, chat allows at least 600 seconds of quiet time, even when an older
connection saved 60 seconds. A remote address uses the saved wait as it is.
The same 5–600 second setting limits catalog checks and other single requests
to the server. **Stop generating** still cancels the turn. If a model keeps
failing, check RAM and graphics memory, try a smaller model, and read the
server's own logs. A longer wait does not make a model fit in memory. Close
other heavy work or choose a smaller installed model when memory or swap is full.

An input-budget error is not a quiet wait or a connection timeout. It means the
request cannot fit the selected model's input budget even after Sovra leaves out
optional tools, older messages, saved notes, and automatic folder passages. On
smaller local models (8K tokens and below), Sovra also omits optional card and
auto-apply skill prompt sections so ordinary questions fit out of the box. If a
single question or attachment is still too large, shorten it, turn off unneeded
helpers, or choose a model with more room. The saved conversation is unchanged.
Changing the wait time does not raise how much text the model can hold.

Models with less than 2,048 tokens of advertised context (such as tiny
text-continuation models added from **Training**) are hidden from chat pickers
and kept under **Other specialist tools**. Common local server errors such as out
of memory, a missing model, or an upstream context-length refusal are shown in
plain language.
