// Trinkets: headless export of decompiled C, strings, imports and functions.
// Usage (headless post-script): -postScript TrinketsExport.java <outdir>
//@category Trinkets

import ghidra.app.decompiler.DecompInterface;
import ghidra.app.decompiler.DecompileResults;
import ghidra.app.script.GhidraScript;
import ghidra.program.model.data.StringDataInstance;
import ghidra.program.model.listing.Data;
import ghidra.program.model.listing.DataIterator;
import ghidra.program.model.listing.Function;
import ghidra.program.model.listing.FunctionIterator;
import ghidra.program.model.symbol.Symbol;
import ghidra.program.model.symbol.SymbolType;

import java.io.File;
import java.io.PrintWriter;
import java.nio.charset.StandardCharsets;

public class TrinketsExport extends GhidraScript {

    @Override
    public void run() throws Exception {
        String[] args = getScriptArgs();
        File out = new File(args.length > 0 ? args[0] : ".");
        out.mkdirs();
        String base = currentProgram.getName();

        // Imports
        try (PrintWriter w = new PrintWriter(new File(out, base + ".imports.txt"), StandardCharsets.UTF_8)) {
            for (Symbol s : currentProgram.getSymbolTable().getExternalSymbols()) {
                w.println(s.getParentNamespace().getName() + "!" + s.getName());
            }
        }

        // Exports / entry points
        try (PrintWriter w = new PrintWriter(new File(out, base + ".exports.txt"), StandardCharsets.UTF_8)) {
            for (Symbol s : currentProgram.getSymbolTable().getAllSymbols(true)) {
                if (s.isExternalEntryPoint()) {
                    w.println(s.getAddress() + "  " + s.getName());
                }
            }
        }

        // Strings (defined string data) with address
        try (PrintWriter w = new PrintWriter(new File(out, base + ".strings.tsv"), StandardCharsets.UTF_8)) {
            DataIterator it = currentProgram.getListing().getDefinedData(true);
            while (it.hasNext() && !monitor.isCancelled()) {
                Data d = it.next();
                StringDataInstance sdi = StringDataInstance.getStringDataInstance(d);
                if (sdi != StringDataInstance.NULL_INSTANCE) {
                    String v = sdi.getStringValue();
                    if (v != null) {
                        w.println(d.getAddress() + "\t" + v.replace("\t", "\\t").replace("\r", "\\r").replace("\n", "\\n"));
                    }
                }
            }
        }

        // Functions list + decompiled C
        DecompInterface di = new DecompInterface();
        di.openProgram(currentProgram);
        int n = 0, failed = 0;
        try (PrintWriter fl = new PrintWriter(new File(out, base + ".functions.tsv"), StandardCharsets.UTF_8);
             PrintWriter c = new PrintWriter(new File(out, base + ".decomp.c"), StandardCharsets.UTF_8)) {
            FunctionIterator fi = currentProgram.getFunctionManager().getFunctions(true);
            while (fi.hasNext() && !monitor.isCancelled()) {
                Function f = fi.next();
                fl.println(f.getEntryPoint() + "\t" + f.getBody().getNumAddresses() + "\t" + f.getName()
                        + (f.isThunk() ? "\tthunk" : "") + (f.isExternal() ? "\texternal" : ""));
                if (f.isExternal() || f.isThunk()) continue;
                DecompileResults r = di.decompileFunction(f, 60, monitor);
                c.println("// ==== " + f.getName() + " @ " + f.getEntryPoint());
                if (r != null && r.decompileCompleted() && r.getDecompiledFunction() != null) {
                    c.println(r.getDecompiledFunction().getC());
                } else {
                    failed++;
                    c.println("// decompile failed: " + (r == null ? "null" : r.getErrorMessage()));
                }
                n++;
            }
        }
        di.dispose();
        println("TrinketsExport: " + base + " functions=" + n + " failed=" + failed);
    }
}
