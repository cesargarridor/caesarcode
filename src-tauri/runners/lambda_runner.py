"""Runner local de AWS Lambda (CaesarCode).

Uso: python lambda_runner.py <ruta/lambda_function.py> [handler] [event.json]
Carga el módulo, construye un `context` simulado y ejecuta handler(event, context).
"""
import importlib.util
import json
import os
import sys
import time
import traceback
import uuid


class LambdaContext:
    def __init__(self, function_name, memory_mb=128, timeout_s=300):
        self.function_name = function_name
        self.function_version = "$LATEST"
        self.memory_limit_in_mb = memory_mb
        self.invoked_function_arn = "arn:aws:lambda:local:000000000000:function:" + function_name
        self.aws_request_id = str(uuid.uuid4())
        self.log_group_name = "/aws/lambda/" + function_name
        self.log_stream_name = time.strftime("%Y/%m/%d") + "/[$LATEST]" + uuid.uuid4().hex
        self.identity = None
        self.client_context = None
        self._deadline = time.time() + timeout_s

    def get_remaining_time_in_millis(self):
        return max(0, int((self._deadline - time.time()) * 1000))


def main(argv):
    if len(argv) < 2:
        print("uso: lambda_runner.py <lambda_function.py> [handler] [event.json]", file=sys.stderr)
        return 2
    path = os.path.abspath(argv[1])
    handler_name = argv[2] if len(argv) > 2 and argv[2] else "lambda_handler"
    event = {}
    if len(argv) > 3 and argv[3]:
        try:
            with open(argv[3], "r", encoding="utf-8-sig") as f:
                text = f.read().strip()
            event = json.loads(text) if text else {}
        except Exception as e:  # noqa: BLE001
            print("No se pudo leer el evento %s: %s" % (argv[3], e), file=sys.stderr)
            return 2

    folder = os.path.dirname(path)
    function_name = os.environ.get("AWS_LAMBDA_FUNCTION_NAME") or os.path.basename(folder) or "lambda"
    os.environ.setdefault("AWS_LAMBDA_FUNCTION_NAME", function_name)
    os.environ.setdefault("AWS_LAMBDA_FUNCTION_MEMORY_SIZE", "128")
    os.environ.setdefault("AWS_EXECUTION_ENV", "AWS_Lambda_python3")
    os.environ.setdefault("_HANDLER", os.path.splitext(os.path.basename(path))[0] + "." + handler_name)
    sys.path.insert(0, folder)

    context = LambdaContext(
        function_name,
        int(os.environ.get("AWS_LAMBDA_FUNCTION_MEMORY_SIZE", "128")),
        int(os.environ.get("LAMBDA_TIMEOUT_SECONDS", "300")),
    )
    print("START RequestId: %s  Function: %s" % (context.aws_request_id, function_name), flush=True)
    start = time.perf_counter()
    status = 0
    try:
        spec = importlib.util.spec_from_file_location(os.path.splitext(os.path.basename(path))[0], path)
        module = importlib.util.module_from_spec(spec)
        sys.modules[spec.name] = module
        spec.loader.exec_module(module)
        handler = getattr(module, handler_name)
        result = handler(event, context)
        print("\n--- Respuesta ---", flush=True)
        print(json.dumps(result, indent=2, ensure_ascii=False, default=str), flush=True)
    except BaseException:  # noqa: BLE001
        status = 1
        print("\n--- Excepción ---", file=sys.stderr, flush=True)
        traceback.print_exc()
    ms = (time.perf_counter() - start) * 1000
    print("END RequestId: %s" % context.aws_request_id, flush=True)
    print("REPORT RequestId: %s  Duration: %.2f ms  Status: %s" % (context.aws_request_id, ms, "error" if status else "ok"), flush=True)
    return status


if __name__ == "__main__":
    sys.exit(main(sys.argv))
