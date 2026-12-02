using System.Linq;
using Mono.Cecil;
using Mono.Cecil.Cil;

if (args.Length != 4)
{
    Console.Error.WriteLine("Usage: DurangoCE.ModInjector <ManagedDir> <InAsmPath> <OutAsmPath> <ModDllPath>");
    return 1;
}

string managedDir = args[0];
string asmPath = args[1];
string outPath = args[2];
string modDll = args[3];

var resolver = new DefaultAssemblyResolver();
resolver.AddSearchDirectory(managedDir);

using var modAsm = AssemblyDefinition.ReadAssembly(modDll, new ReaderParameters { AssemblyResolver = resolver });
var initMethodDef = modAsm.MainModule
    .GetType("DurangoCE.ClientMod.Bootstrap")?
    .Methods.FirstOrDefault(m => m.Name == "Init" && m.IsStatic && m.Parameters.Count == 0);
if (initMethodDef == null)
{
    Console.Error.WriteLine("[injector] Could not find DurangoCE.ClientMod.Bootstrap::Init()");
    return 2;
}

using (var asm = AssemblyDefinition.ReadAssembly(asmPath, new ReaderParameters { AssemblyResolver = resolver, ReadWrite = false }))
{
    var bootType = asm.MainModule.GetType("OffServerShaderRemapDriver");
    var bootMethod = bootType?.Methods.FirstOrDefault(m => m.Name == "Boot" && m.IsStatic);
    if (bootMethod == null || !bootMethod.HasBody)
    {
        Console.Error.WriteLine("[injector] Could not find OffServerShaderRemapDriver::Boot()");
        return 3;
    }

    bool alreadyHooked = bootMethod.Body.Instructions.Any(ins =>
        ins.OpCode == OpCodes.Call &&
        ins.Operand is MethodReference mr &&
        mr.DeclaringType.FullName == "DurangoCE.ClientMod.Bootstrap" &&
        mr.Name == "Init");

    if (!alreadyHooked)
    {
        var importedInit = asm.MainModule.ImportReference(initMethodDef);
        var il = bootMethod.Body.GetILProcessor();
        il.InsertBefore(bootMethod.Body.Instructions[0], il.Create(OpCodes.Call, importedInit));
    }

    PatchRealWorldTimesToUtc(asm.MainModule);

    asm.Write(outPath);
}

Console.WriteLine("[injector] Hooked OffServerShaderRemapDriver::Boot -> DurangoCE.ClientMod.Bootstrap::Init() and standardized real-world times to UTC.");
return 0;

static void PatchRealWorldTimesToUtc(ModuleDefinition module)
{
    MethodReference? dateTimeUtcNow = null;
    MethodReference? dateTimeToUniversal = null;
    MethodReference? dateTimeOffsetToUniversal = null;
    MethodReference? unixToUtcRef = null;

    foreach (var type in module.GetTypes())
    {
        if (type.FullName == "Durango.Utils.Times")
        {
            var m = type.Methods.FirstOrDefault(x => x.Name == "UnixTimeToDateTimeUtc");
            if (m != null)
            {
                unixToUtcRef = m;
            }
        }
        foreach (var method in type.Methods)
        {
            if (!method.HasBody) continue;
            foreach (var ins in method.Body.Instructions)
            {
                if (ins.Operand is MethodReference mr && mr.DeclaringType.FullName == "System.DateTime")
                {
                    if (dateTimeUtcNow == null && mr.Name == "get_UtcNow")
                    {
                        dateTimeUtcNow = mr;
                    }
                    else if (dateTimeUtcNow == null && mr.Name == "get_Now")
                    {
                        dateTimeUtcNow = new MethodReference("get_UtcNow", mr.ReturnType, mr.DeclaringType)
                        {
                            HasThis = false
                        };
                    }
                    if (dateTimeToUniversal == null && mr.Name == "ToUniversalTime")
                    {
                        dateTimeToUniversal = mr;
                    }
                    else if (dateTimeToUniversal == null && mr.Name == "ToLocalTime")
                    {
                        dateTimeToUniversal = new MethodReference("ToUniversalTime", mr.ReturnType, mr.DeclaringType)
                        {
                            HasThis = true
                        };
                    }
                }
                else if (ins.Operand is MethodReference mrDto && mrDto.DeclaringType.FullName == "System.DateTimeOffset")
                {
                    if (dateTimeOffsetToUniversal == null && mrDto.Name == "ToUniversalTime")
                    {
                        dateTimeOffsetToUniversal = mrDto;
                    }
                    else if (dateTimeOffsetToUniversal == null && mrDto.Name == "ToLocalTime")
                    {
                        dateTimeOffsetToUniversal = new MethodReference("ToUniversalTime", mrDto.ReturnType, mrDto.DeclaringType)
                        {
                            HasThis = true
                        };
                    }
                }
            }
        }
    }

    int patchedMethods = 0;

    foreach (var type in module.GetTypes())
    {
        string full = type.FullName;
        // Skip internal log/screenshot filename formatters (colons are invalid in filenames on Windows/Wine).
        if (full == "ErrorReporter" || full == "ScreenshotManager" || full == "GameManager" ||
            full == "Durango.UI.ScreenCaptureGroup" || full.StartsWith("Durango.Development.", StringComparison.Ordinal))
        {
            continue;
        }

        foreach (var method in type.Methods)
        {
            if (!method.HasBody) continue;
            var body = method.Body;
            var instrs = body.Instructions;
            bool changed = false;

            // 1. Rewrite Durango.Utils.Times.UnixTimeToDateTimeLocal to return UTC directly
            if (full == "Durango.Utils.Times" && method.Name == "UnixTimeToDateTimeLocal" && unixToUtcRef != null)
            {
                body.Variables.Clear();
                body.InitLocals = false;
                var il = body.GetILProcessor();
                instrs.Clear();
                il.Append(il.Create(OpCodes.Ldarg_0));
                il.Append(il.Create(OpCodes.Call, unixToUtcRef));
                il.Append(il.Create(OpCodes.Ret));
                patchedMethods++;
                continue;
            }

            // 1b. Neutralize Durango.Utils.Times.UnixTimeToServerTime to offset 0.0 (UTC)
            if (full == "Durango.Utils.Times" && method.Name == "UnixTimeToServerTime")
            {
                var il = body.GetILProcessor();
                for (int i = 0; i < instrs.Count; i++)
                {
                    if ((instrs[i].OpCode == OpCodes.Callvirt || instrs[i].OpCode == OpCodes.Call) &&
                        instrs[i].Operand is MethodReference mrOff &&
                        mrOff.Name == "GetOffset")
                    {
                        il.Replace(instrs[i], il.Create(OpCodes.Pop));
                        il.InsertAfter(instrs[i], il.Create(OpCodes.Ldc_R8, 0.0));
                        changed = true;
                        break;
                    }
                }
            }

            // 2. Neutralize OffServerEventCalendar._offset writes to 0.0 (UTC)
            if (full == "OffServerEventCalendar" && (method.Name == ".ctor" || method.Name == "ApplySnapshot"))
            {
                var il = body.GetILProcessor();
                for (int i = 0; i < instrs.Count; i++)
                {
                    if (instrs[i].OpCode == OpCodes.Stfld &&
                        instrs[i].Operand is FieldReference fr &&
                        fr.FullName == "System.Double OffServerEventCalendar::_offset")
                    {
                        // Guard idempotency: skip if already preceded by pop + ldc.r8 0.0
                        bool alreadyZeroed = i >= 2 &&
                            instrs[i - 2].OpCode == OpCodes.Pop &&
                            instrs[i - 1].OpCode == OpCodes.Ldc_R8 &&
                            instrs[i - 1].Operand is double dv && dv == 0.0;
                        if (!alreadyZeroed)
                        {
                            var stfld = instrs[i];
                            var popIns = il.Create(OpCodes.Pop);
                            var zeroIns = il.Create(OpCodes.Ldc_R8, 0.0);
                            il.InsertBefore(stfld, popIns);
                            il.InsertBefore(stfld, zeroIns);
                            foreach (var other in instrs)
                            {
                                if (other.Operand == stfld)
                                {
                                    other.Operand = popIns;
                                }
                            }
                            i += 2;
                            changed = true;
                        }
                    }
                }
            }

            for (int i = 0; i < instrs.Count; i++)
            {
                var ins = instrs[i];

                // 3. Replace DateTime.ToLocalTime() & DateTimeOffset.ToLocalTime() -> ToUniversalTime() in non-log UI/logic
                if (dateTimeToUniversal != null &&
                    (ins.OpCode == OpCodes.Call || ins.OpCode == OpCodes.Callvirt) &&
                    ins.Operand is MethodReference mrLocal &&
                    mrLocal.DeclaringType.FullName == "System.DateTime" &&
                    mrLocal.Name == "ToLocalTime")
                {
                    ins.Operand = dateTimeToUniversal;
                    changed = true;
                }
                if (dateTimeOffsetToUniversal != null &&
                    (ins.OpCode == OpCodes.Call || ins.OpCode == OpCodes.Callvirt) &&
                    ins.Operand is MethodReference mrDtoLocal &&
                    mrDtoLocal.DeclaringType.FullName == "System.DateTimeOffset" &&
                    mrDtoLocal.Name == "ToLocalTime")
                {
                    ins.Operand = dateTimeOffsetToUniversal;
                    changed = true;
                }

                // 4. Replace DateTime.get_Now -> DateTime.get_UtcNow for targeted UI/maintenance/dialogue classes
                if (dateTimeUtcNow != null &&
                    (full == "Durango.UI.NetworkStatusWidget" ||
                     full == "Durango.UI.EstateGroup" ||
                     full == "Durango.Logic.Clusters.Maintenance" ||
                     full == "Durango.Prologue.ConditionalText") &&
                    (ins.OpCode == OpCodes.Call || ins.OpCode == OpCodes.Callvirt) &&
                    ins.Operand is MethodReference mrNow &&
                    mrNow.DeclaringType.FullName == "System.DateTime" &&
                    mrNow.Name == "get_Now")
                {
                    ins.Operand = dateTimeUtcNow;
                    changed = true;
                }

                // 5. Replace TimeSpan.FromHours(7.0) -> TimeSpan.FromHours(0.0) in OffServerRankedPages
                if (full == "OffServerRankedPages" &&
                    i > 0 &&
                    ins.OpCode == OpCodes.Call &&
                    ins.Operand is MethodReference mrFromHours &&
                    mrFromHours.DeclaringType.FullName == "System.TimeSpan" &&
                    mrFromHours.Name == "FromHours" &&
                    instrs[i - 1].OpCode == OpCodes.Ldc_R8 &&
                    instrs[i - 1].Operand is double hrs &&
                    Math.Abs(hrs) > 0.001)
                {
                    instrs[i - 1].Operand = 0.0;
                    changed = true;
                }

                // 6. Standardize real-world time format strings to "HH:mm:ss UTC"
                if (ins.OpCode == OpCodes.Ldstr && ins.Operand is string s)
                {
                    string? updated = null;
                    if (full == "Durango.UI.NetworkStatusWidget" && method.Name == "RefreshTime" && s == "HH:mm")
                    {
                        updated = "HH:mm:ss UTC";
                    }
                    else if ((full == "Durango.UI.EstateGroup" && method.Name == "ShowExtendEstatePopup" && s == "g") ||
                             (full == "Durango.UI.ClanBaseLostWidget" && method.Name == "Set" && s == "g"))
                    {
                        updated = "yyyy-MM-dd HH:mm:ss UTC";
                    }
                    else if (full == "Durango.UI.WarpRushRanking/TabInfo" && method.Name == "GetTabName" && s == "{0:M.d}~{1:M.d}")
                    {
                        updated = "{0:M.d}~{1:M.d} UTC";
                    }
                    else if ((full == "Durango.UI.QuestBannerWidget" || full == "Durango.UI.WarpRushLobby") && s == "{0:m} {0:HH:mm}")
                    {
                        updated = "{0:m} {0:HH:mm:ss} UTC";
                    }
                    else if (full == "Durango.Logic.Clusters.Maintenance" && method.Name == "GetTimeString" && s == "HH:mm")
                    {
                        updated = "HH:mm:ss UTC";
                    }
                    else if (full == "L10N.T" && method.Name == "ReformCultureInfo" && s == "hh:mm tt")
                    {
                        updated = "HH:mm:ss UTC";
                    }
                    else if (full == "OffServerEventCalendar" || full == "OffServerRankedPages")
                    {
                        if (s == "dd/MM HH:mm" || s == "dd/MM HH:mm:ss")
                        {
                            updated = "dd/MM HH:mm:ss UTC";
                        }
                        else if (s == "HH:mm" || s == "HH:mm:ss")
                        {
                            updated = "HH:mm:ss UTC";
                        }
                    }

                    if (updated != null && updated != s)
                    {
                        ins.Operand = updated;
                        changed = true;
                    }
                }
            }

            if (changed)
            {
                patchedMethods++;
            }
        }
    }

    Console.WriteLine($"[injector] PatchRealWorldTimesToUtc updated {patchedMethods} method(s).");
}
