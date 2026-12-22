---
title: Práticas de Revisão de Código em Equipes Pequenas
authors:
  - Beatriz Almeida
  - Rafael Duarte
year: 2025
keywords:
  - revisão de código
  - engenharia de software
  - equipes pequenas
lang: pt
pages: 2
fonts:
  - Times-Bold
  - Times-Italic
  - Times-Roman
source: pt-tables-two-column.pdf
tags: [article]
---

# Práticas de Revisão de Código em Equipes Pequenas

Beatriz Almeida, Rafael Duarte

*Departamento de Computação, Universidade Federal do Vale, 2025*

> [!abstract] Resumo
> A revisão de código é comum em empresas grandes, mas pouco se sabe sobre equipes com menos de dez pessoas. Este trabalho acompanhou três equipes durante seis meses e descreve como elas revisam, quanto tempo gastam e quais defeitos encontram.

## 1. Introdução

Revisar o código de colegas ajuda a encontrar defeitos e a espalhar o conhecimento sobre o sistema. Em equipes pequenas, porém, cada revisão ocupa uma parte maior do tempo disponível.

A Tabela 1 resume as três equipes acompanhadas. Todas usam o mesmo serviço de hospedagem e registram as revisões na própria ferramenta.

| Equipe | Pessoas | Revisões |
| --- | :---: | :---: |
| Azul | 4 | 212 |
| Verde | 7 | 538 |
| Laranja | 9 | |

*Tabela 1: Equipes acompanhadas. A equipe Laranja não registrou o total.*

As entrevistas foram gravadas com autorização e transcritas pelos autores. Nenhum nome de pessoa ou de empresa aparece nos dados publicados.

## 2. Método

O estudo combinou a leitura dos registros com entrevistas curtas. Primeiro foram reunidas todas as revisões abertas no período, com o autor, o revisor e a duração de cada uma.

Depois, duas pessoas classificaram os comentários de forma independente. As divergências foram resolvidas em reuniões semanais, até que as duas classificações fossem iguais.

Por fim, cada equipe recebeu um relatório com os próprios números e comentou os resultados. Esses comentários ajudaram a explicar as diferenças entre as equipes.

O período de seis meses incluiu ao menos duas entregas de cada equipe, o que permitiu comparar semanas tranquilas com semanas de maior pressão.

*Tabela 2: Etapas da revisão observadas nas equipes.*

| Etapa | Descrição | Duração | Responsável |
| --- | --- | --- | --- |
| Preparação | O autor divide a alteração em partes pequenas, escreve um resumo do objetivo e confere se os testes automáticos passaram. | 15 min | Autor |
| Leitura | O revisor lê a alteração inteira antes de comentar e anota as dúvidas que não consegue resolver sozinho. | 40 min | Revisor convidado |
| Discussão | Autor e revisor conversam sobre os comentários. | | Autor e revisor |
| Integração | A alteração é incorporada ao sistema depois de aprovada. | 5 min | Autor |

## 3. Resultados

A Tabela 2 descreve as etapas comuns às três equipes. A leitura ocupa a maior parte do tempo, e a discussão varia tanto que nenhuma equipe conseguiu estimar a sua duração.

Alterações com menos de cem linhas foram revisadas no mesmo dia em quase todos os casos. As maiores esperaram, em média, três dias por um revisor.

## 4. Conclusão

Equipes pequenas revisam com frequência e sem processos pesados. Dividir as alterações foi a prática que mais reduziu o tempo de espera.

Os defeitos mais citados foram casos extremos sem tratamento e nomes pouco claros. Problemas de desempenho quase não apareceram nos comentários.

As pessoas entrevistadas valorizam mais o aprendizado do que os defeitos encontrados, sobretudo as que entraram na equipe há menos de um ano.

## Referências

- [1] A. Bacchelli e C. Bird. Expectativas e resultados da revisão de código. 2013.
- [2] P. Rigby e M. Storey. Revisão aberta em projetos de software livre. 2011.
